//! Finding phones on the local network with Windows' own DNS-SD (mDNS)
//! service. Windows does the listening, so this program opens no port and the
//! firewall never asks.

use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::NetworkManagement::Dns::*;
use windows::core::{PCWSTR, PWSTR};

use crate::Result;

/// DnsServiceBrowse's "started, answers will follow".
const PENDING: i32 = 9506;

/// One device that answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The name it announces, like "Galaxy A54".
    pub name: String,
    pub addr: IpAddr,
    pub port: u16,
    /// Its TXT properties, like ("id", "3F-A0-12-9C").
    pub props: Vec<(String, String)>,
}

impl Found {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct Partial {
    /// The instance name as announced, with its capitals.
    shown: String,
    target: Option<String>,
    port: Option<u16>,
    props: Vec<(String, String)>,
}

#[derive(Default)]
struct Heard {
    /// By full instance name, like "Galaxy._mictime._tcp.local".
    instances: HashMap<String, Partial>,
    /// Host name to address, from A records.
    hosts: HashMap<String, Ipv4Addr>,
}

/// Far more phones than any network has. Stops a flood of made-up ones.
const MAX_INSTANCES: usize = 32;

impl Heard {
    fn instance(&mut self, name: String) -> Option<&mut Partial> {
        if self.instances.len() >= MAX_INSTANCES && !self.instances.contains_key(&name) {
            return None;
        }
        Some(self.instances.entry(name).or_default())
    }
}

fn text(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: Windows hands us valid, null-terminated wide strings in records.
    unsafe { p.to_string() }.unwrap_or_default()
}

fn key(name: &str) -> String {
    name.trim_end_matches('.').to_lowercase()
}

unsafe extern "system" fn on_heard(
    _status: u32,
    context: *const c_void,
    mut record: *const DNS_RECORDW,
) {
    // SAFETY: `context` is the Arc made in `browse`, which is never released
    // (see there), so it is valid for as long as Windows can call us.
    let heard = unsafe { &*(context as *const Mutex<Heard>) };
    let first = record;
    let mut h = heard.lock().unwrap();
    while !record.is_null() {
        // SAFETY: Windows gives a valid linked list of records; each union is
        // read according to its type field.
        let r = unsafe { &*record };
        let name = key(&text(r.pName));
        match DNS_TYPE(r.wType) {
            DNS_TYPE_PTR => {
                let shown = text(unsafe { r.Data.PTR.pNameHost });
                if let Some(p) = h.instance(key(&shown)) {
                    p.shown = shown.trim_end_matches('.').to_owned();
                }
            }
            DNS_TYPE_SRV => {
                let srv = unsafe { &r.Data.SRV };
                if let Some(p) = h.instance(name) {
                    p.target = Some(key(&text(srv.pNameTarget)));
                    p.port = Some(srv.wPort);
                }
            }
            DNS_TYPE_TEXT => {
                let txt = unsafe { &r.Data.TXT };
                let strings = unsafe {
                    std::slice::from_raw_parts(
                        txt.pStringArray.as_ptr(),
                        txt.dwStringCount as usize,
                    )
                };
                let props = strings
                    .iter()
                    .filter_map(|s| {
                        let s = text(*s);
                        let (k, v) = s.split_once('=')?;
                        Some((k.to_owned(), v.to_owned()))
                    })
                    .collect();
                if let Some(p) = h.instance(name) {
                    p.props = props;
                }
            }
            DNS_TYPE_A => {
                // Stored in network byte order.
                let ip = unsafe { r.Data.A.IpAddress };
                if h.hosts.len() < MAX_INSTANCES || h.hosts.contains_key(&name) {
                    h.hosts.insert(name, Ipv4Addr::from(u32::from_be(ip)));
                }
            }
            _ => {}
        }
        record = r.pNext;
    }
    drop(h);
    if !first.is_null() {
        // SAFETY: the list is ours to free, once, after reading it.
        unsafe { DnsFree(Some(first as *const c_void), DnsFreeRecordList) };
    }
}

/// Asks the network for `service` (like "_mictime._tcp.local") and collects
/// what answers within `wait`.
pub fn browse(service: &str, wait: Duration) -> Result<Vec<Found>> {
    let heard = Arc::new(Mutex::new(Heard::default()));
    // Windows may still call back briefly after cancelling, so the callback's
    // copy is deliberately never released: a few bytes per search.
    let context = Arc::into_raw(heard.clone()) as *mut c_void;
    let name: Vec<u16> = service.encode_utf16().chain([0]).collect();
    let request = DNS_SERVICE_BROWSE_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1.0,
        InterfaceIndex: 0,
        QueryName: PCWSTR(name.as_ptr()),
        Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 {
            pBrowseCallback: Some(on_heard),
        },
        pQueryContext: context,
    };
    let mut cancel = DNS_SERVICE_CANCEL::default();
    // SAFETY: `request` and `name` outlive the call; `cancel` is filled in by Windows.
    let status = unsafe { DnsServiceBrowse(&request, &mut cancel) };
    if status != PENDING {
        return Err(format!("network search failed to start (error {status})").into());
    }
    std::thread::sleep(wait);
    // SAFETY: `cancel` came from the successful DnsServiceBrowse above.
    unsafe { DnsServiceBrowseCancel(&cancel) };

    let h = heard.lock().unwrap();
    // Usually the address comes only from asking Windows to resolve. All at
    // once, so many announcements take no longer than one.
    let resolved: HashMap<&String, Ipv4Addr> = std::thread::scope(|s| {
        let asked: Vec<_> = h
            .instances
            .iter()
            .filter(|(_, p)| p.port.is_some())
            .filter(|(_, p)| p.target.as_ref().is_some_and(|t| !h.hosts.contains_key(t)))
            .map(|(i, p)| {
                let name = if p.shown.is_empty() { i } else { &p.shown };
                (i, s.spawn(move || resolve(name)))
            })
            .collect();
        asked
            .into_iter()
            .filter_map(|(i, t)| Some((i, t.join().ok()??)))
            .collect()
    });
    let suffix = format!(".{}", key(service));
    let mut found = Vec::new();
    for (instance, p) in &h.instances {
        let (Some(target), Some(port)) = (&p.target, p.port) else {
            continue;
        };
        let Some(addr) = h.hosts.get(target).or_else(|| resolved.get(instance)) else {
            continue;
        };
        let shown = if p.shown.is_empty() {
            instance
        } else {
            &p.shown
        };
        // The service part is the last bytes; cut it whatever its capitals.
        let name = if shown.to_lowercase().ends_with(&suffix) {
            &shown[..shown.len() - suffix.len()]
        } else {
            shown
        };
        found.push(Found {
            name: name.to_owned(),
            addr: IpAddr::V4(*addr),
            port,
            props: p.props.clone(),
        });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

type Resolved = Mutex<Option<Ipv4Addr>>;

unsafe extern "system" fn on_resolved(
    _: u32,
    context: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    if instance.is_null() {
        return;
    }
    // SAFETY: `context` is the never-released Arc from `resolve`; `instance`
    // is valid until we free it here.
    unsafe {
        let slot = &*(context as *const Resolved);
        let i = &*instance;
        if !i.ip4Address.is_null() {
            let ip = *i.ip4Address;
            *slot.lock().unwrap() = Some(Ipv4Addr::from(u32::from_be(ip)));
        }
        DnsServiceFreeInstance(instance);
    }
}

/// Asks Windows for the IPv4 address of one announced instance, waiting up to
/// 1.5 seconds.
fn resolve(instance: &str) -> Option<Ipv4Addr> {
    let slot = Arc::new(Resolved::default());
    // Not released, for the same reason as in `browse`.
    let context = Arc::into_raw(slot.clone()) as *mut c_void;
    let mut name: Vec<u16> = format!("{}.", instance.trim_end_matches('.'))
        .encode_utf16()
        .chain([0])
        .collect();
    let request = DNS_SERVICE_RESOLVE_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1.0,
        InterfaceIndex: 0,
        QueryName: PWSTR(name.as_mut_ptr()),
        pResolveCompletionCallback: Some(on_resolved),
        pQueryContext: context,
    };
    let mut cancel = DNS_SERVICE_CANCEL::default();
    // SAFETY: `request` and `name` outlive the call and the wait below.
    if unsafe { DnsServiceResolve(&request, &mut cancel) } != PENDING {
        return None;
    }
    for _ in 0..75 {
        if let Some(a) = *slot.lock().unwrap() {
            return Some(a);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // SAFETY: from the successful DnsServiceResolve above.
    unsafe { DnsServiceResolveCancel(&cancel) };
    *slot.lock().unwrap()
}

/// Announces a service from this PC until dropped. Used by tests to play the
/// phone's part.
pub struct Advert {
    request: Box<DNS_SERVICE_REGISTER_REQUEST>,
    instance: *mut DNS_SERVICE_INSTANCE,
}

unsafe extern "system" fn registered(
    _: u32,
    _: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    if !instance.is_null() {
        // SAFETY: the completion hands us an instance we must free.
        unsafe { DnsServiceFreeInstance(instance) };
    }
}

/// `instance` is the full name, like "Test phone._mictime._tcp.local".
/// Windows announces this PC's own addresses with it.
pub fn advertise(instance: &str, port: u16, props: &[(&str, &str)]) -> Result<Advert> {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into()) + ".local";
    let (name, host) = (wide(instance), wide(&host));
    let keys: Vec<Vec<u16>> = props.iter().map(|(k, _)| wide(k)).collect();
    let values: Vec<Vec<u16>> = props.iter().map(|(_, v)| wide(v)).collect();
    let key_ptrs: Vec<PCWSTR> = keys.iter().map(|k| PCWSTR(k.as_ptr())).collect();
    let value_ptrs: Vec<PCWSTR> = values.iter().map(|v| PCWSTR(v.as_ptr())).collect();
    // SAFETY: every string outlives the call, which copies them.
    let made = unsafe {
        DnsServiceConstructInstance(
            PCWSTR(name.as_ptr()),
            PCWSTR(host.as_ptr()),
            None,
            None,
            port,
            0,
            0,
            props.len() as u32,
            key_ptrs.as_ptr(),
            value_ptrs.as_ptr(),
        )
    };
    if made.is_null() {
        return Err("could not describe the service".into());
    }
    let request = Box::new(DNS_SERVICE_REGISTER_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1.0,
        InterfaceIndex: 0,
        pServiceInstance: made,
        pRegisterCompletionCallback: Some(registered),
        ..Default::default()
    });
    // SAFETY: `request` is boxed, so it stays put until DnsServiceDeRegister in Drop.
    let status = unsafe { DnsServiceRegister(&*request, None) };
    if status as i32 != PENDING {
        // SAFETY: not handed to Windows, so still ours.
        unsafe { DnsServiceFreeInstance(made) };
        return Err(format!("could not announce the service (error {status})").into());
    }
    Ok(Advert {
        request,
        instance: made,
    })
}

impl Drop for Advert {
    fn drop(&mut self) {
        // SAFETY: the same request that registered it; the instance is freed
        // after Windows has stopped announcing it.
        unsafe {
            DnsServiceDeRegister(&*self.request, None);
            std::thread::sleep(Duration::from_millis(200));
            DnsServiceFreeInstance(self.instance);
        }
    }
}
