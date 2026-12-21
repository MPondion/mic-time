//! The supervisor: one thread that finds the phone, calls it, pairs when a
//! person says yes, keeps the link alive and calls again when it drops. A UI
//! reads `snapshot()` and calls methods; it never touches audio.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mic_core::playout::Stats;
use mic_dsp::Controls;
use mic_link::{Identity, MAX_DATAGRAM, Refusal};
use mic_net::{Hello, PhoneState, Settings, TIMEOUT_US};

use crate::discover::{self, Group, Nearby};
use crate::receiver::{Link, Receiver, ReceiverConfig, Started, micros};
use crate::{Result, store};

/// Which phone to call.
#[derive(Clone, Debug)]
pub enum Target {
    Address {
        tcp: SocketAddr,
        udp: SocketAddr,
    },
    /// Look for it on the network, every time it is called.
    Find,
}

impl Target {
    /// A phone at `ip`, on the app's port.
    pub fn at(ip: IpAddr) -> Self {
        let a = SocketAddr::new(ip, mic_link::PORT);
        Target::Address { tcp: a, udp: a }
    }
}

pub struct Config {
    /// This PC's name, as the phone shows it.
    pub name: String,
    pub target: Target,
    /// The first call may pair with a phone a person confirms. Calls after a
    /// drop never pair.
    pub may_pair: bool,
    /// Keep calling when the first call finds the phone busy or unreachable,
    /// as a program in the tray should. Otherwise the first error is final.
    pub keep_trying: bool,
    pub receiver: ReceiverConfig,
    pub settings: Settings,
    /// How long a pairing code waits for `answer_pairing`.
    pub answer_within: Duration,
    /// How often to look again when no phone was found.
    pub search_every: Duration,
    pub search: fn(Duration) -> Result<Vec<Nearby>>,
}

impl Config {
    /// The production timings and the real network search.
    pub fn new(name: String, target: Target, receiver: ReceiverConfig, settings: Settings) -> Self {
        Self {
            name,
            target,
            may_pair: true,
            keep_trying: false,
            receiver,
            settings,
            answer_within: mic_link::ANSWER_WITHIN,
            search_every: Duration::from_secs(3),
            search: discover::search,
        }
    }
}

/// A phone the person can pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Searching,
    /// More than one phone would do: `pick_phone` one of them.
    Several(Vec<Candidate>),
    /// Calling this phone or address, or connected and waiting for its word.
    Calling(String),
    /// Compare `code` with the phone, then `answer_pairing`.
    Pairing {
        phone: String,
        code: String,
    },
    Live,
    PhoneMuted,
    /// The phone could not open its microphone.
    MicFailed,
    /// Was connected; calling again.
    Lost,
    /// No call has worked yet, for this reason; calling again. Only with
    /// `keep_trying`.
    Retrying(String),
    /// The phone no longer knows this PC: pair again. Only with `keep_trying`.
    Forgotten,
    /// Stopped for good, with the reason. Start again to retry.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub state: State,
    pub phone: Option<String>,
    pub stats: Stats,
    /// Loudest sample played since the last snapshot, after effects and mute.
    pub level: f32,
    pub trip_us: Option<i64>,
    pub phone_mic_us: Option<u32>,
    /// Estimated delay from the phone's microphone to this PC's output.
    pub delay_estimate_us: Option<i64>,
    /// Times the phone was called back after a drop. A drop can be over
    /// before any snapshot sees `Lost`; this count still shows it.
    pub reconnects: u32,
}

struct Inner {
    stop: AtomicBool,
    state: Mutex<(State, Option<String>)>,
    answer: Mutex<Option<bool>>,
    answered: Condvar,
    /// Fingerprint of the phone the person picked among several.
    picked: Mutex<Option<String>>,
    receiver: Mutex<Option<Receiver>>,
    started: Mutex<Option<Started>>,
    /// Effect settings wanted, and whether the chain still has to take them.
    effects: Mutex<(mic_dsp::Settings, bool)>,
    controls: Mutex<Option<Controls>>,
    muted: AtomicBool,
    reconnects: AtomicU32,
    link: Arc<Link>,
    clock: Instant,
    frame_us: i64,
}

impl Inner {
    fn set(&self, state: State) {
        self.state.lock().unwrap().0 = state;
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Hands pending effect settings to the chain, if it can take them.
    fn push_effects(&self) {
        let mut e = self.effects.lock().unwrap();
        if e.1
            && let Some(c) = self.controls.lock().unwrap().as_mut()
            && c.set(e.0)
        {
            e.1 = false;
        }
    }

    /// The freshest word from the phone, if it is recent.
    fn fresh(&self) -> Option<(mic_net::Status, i64, i64)> {
        let now = micros(self.clock);
        let last = *self.link.last.lock().unwrap();
        last.filter(|(_, at, _)| now - at < TIMEOUT_US)
    }
}

pub struct Pc {
    inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
}

impl Pc {
    pub fn start(cfg: Config) -> Result<Pc> {
        if let Target::Address { tcp, udp } = cfg.target
            && !(mic_net::is_local(tcp.ip()) && mic_net::is_local(udp.ip()))
        {
            return Err(format!("{} is not on this network, so it is not called", tcp.ip()).into());
        }
        let me = store::identity()?;
        let first = match &cfg.target {
            Target::Address { tcp, .. } => State::Calling(tcp.ip().to_string()),
            Target::Find => State::Searching,
        };
        let inner = Arc::new(Inner {
            stop: AtomicBool::new(false),
            state: Mutex::new((first, None)),
            answer: Mutex::new(None),
            answered: Condvar::new(),
            picked: Mutex::new(None),
            receiver: Mutex::new(None),
            started: Mutex::new(None),
            effects: Mutex::new((cfg.receiver.effects, false)),
            controls: Mutex::new(None),
            muted: AtomicBool::new(false),
            reconnects: AtomicU32::new(0),
            link: Link::new(),
            clock: Instant::now(),
            frame_us: cfg.settings.frame.micros(),
        });
        let shared = inner.clone();
        let thread = std::thread::spawn(move || supervise(&shared, cfg, &me));
        Ok(Pc {
            inner,
            thread: Some(thread),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        let (state, phone) = self.inner.state.lock().unwrap().clone();
        let receiver = self.inner.receiver.lock().unwrap();
        let (stats, level) = receiver
            .as_ref()
            .map_or((Stats::default(), 0.0), |r| (r.stats(), r.out_peak()));
        let fresh = self.inner.fresh();
        let delay = fresh.map(|(s, _, trip)| {
            // 2.5 ms is the codec. The PC's own output and cable come on top.
            i64::from(s.mic_delay_us) + self.inner.frame_us + 2_500 + trip / 2 + stats.wait_us
        });
        Snapshot {
            state,
            phone,
            stats,
            level,
            trip_us: fresh.map(|f| f.2),
            phone_mic_us: fresh.map(|f| f.0.mic_delay_us),
            delay_estimate_us: delay,
            reconnects: self.inner.reconnects.load(Ordering::Relaxed),
        }
    }

    /// What the receiver opened, once the phone first answered.
    pub fn started(&self) -> Option<Started> {
        self.inner.started.lock().unwrap().clone()
    }

    /// The person's verdict on the pairing code shown.
    pub fn answer_pairing(&self, matches: bool) {
        *self.inner.answer.lock().unwrap() = Some(matches);
        self.inner.answered.notify_all();
    }

    /// Calls this one of the phones `State::Several` named.
    pub fn pick_phone(&self, fingerprint: &str) {
        *self.inner.picked.lock().unwrap() = Some(fingerprint.into());
        self.inner.set(State::Searching);
    }

    /// Takes effect within a few milliseconds while connected, or on connect.
    pub fn set_effects(&self, e: mic_dsp::Settings) {
        *self.inner.effects.lock().unwrap() = (e, true);
        self.inner.push_effects();
    }

    pub fn set_muted(&self, muted: bool) {
        self.inner.muted.store(muted, Ordering::Relaxed);
        if let Some(r) = self.inner.receiver.lock().unwrap().as_ref() {
            r.set_muted(muted);
        }
    }

    /// Breaks in the sound since the last call, and what caused them.
    pub fn take_gaps(&self) -> Vec<crate::gaps::Gap> {
        let receiver = self.inner.receiver.lock().unwrap();
        receiver
            .as_ref()
            .map(Receiver::take_gaps)
            .unwrap_or_default()
    }

    /// Playout, effect and delay figures while the phone is answering.
    pub fn report(&self) -> Option<String> {
        let (s, _, trip) = self.inner.fresh()?;
        let receiver = self.inner.receiver.lock().unwrap();
        let r = receiver.as_ref()?;
        let p = r.stats().wait_us as f64;
        let total = f64::from(s.mic_delay_us)
            + self.inner.frame_us as f64
            + 2_500.0
            + trip as f64 / 2.0
            + p;
        Some(format!(
            "{}\n       phone mic {:.1} ms  network round trip {:.1} ms  estimated voice-to-PC {:.0} ms",
            r.report(self.inner.clock.elapsed().as_secs()),
            f64::from(s.mic_delay_us) / 1e3,
            trip as f64 / 1e3,
            total / 1e3,
        ))
    }

    /// Hangs up and stops the audio.
    pub fn stop(self) {}
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.inner.answered.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn supervise(inner: &Inner, cfg: Config, me: &Identity) {
    let Config {
        name,
        target,
        may_pair,
        keep_trying,
        receiver,
        settings,
        answer_within,
        search_every,
        search,
    } = cfg;
    let mut receiver_cfg = Some(receiver);
    let clock = inner.clock;
    let link = &inner.link;
    let mut hello: Option<UdpSocket> = None;
    // Closing this tells the phone we left.
    let mut tcp: Option<TcpStream> = None;
    let mut udp_to: Option<SocketAddr> = None;
    let mut connected_once = false;
    // Whom to call, in this order, before looking again.
    let mut queue: VecDeque<(SocketAddr, SocketAddr, String)> = VecDeque::new();
    let mut last_good: Option<SocketAddr> = None;
    let (mut contact, mut retry_at, mut tries, mut next_hello) = (0i64, 0i64, 0u32, 0i64);

    while !inner.stopping() {
        let now = micros(clock);
        if let Some(why) = inner
            .receiver
            .lock()
            .unwrap()
            .as_ref()
            .and_then(Receiver::failure)
        {
            inner.set(State::Failed(format!("output stopped: {why}")));
            break;
        }
        inner.push_effects();
        if now >= next_hello {
            next_hello = now + 1_000_000;
            let mut wire = [0; MAX_DATAGRAM];
            let mut session = link.session.lock().unwrap();
            if let (Some(s), Some(socket), Some(to)) = (session.as_mut(), &hello, udp_to) {
                let h = Hello {
                    settings,
                    stamp: now as u32,
                };
                if let Ok(n) = s.seal(&h.write(), &mut wire) {
                    let _ = socket.send_to(&wire[..n], to);
                }
            }
        }
        let fresh = inner.fresh();
        if let Some((_, at, _)) = fresh {
            contact = contact.max(at);
        }
        let has_session = link.session.lock().unwrap().is_some();
        // Lost: wait out the timeout, then call again, more slowly each time.
        let need_call = !has_session || (fresh.is_none() && now - contact > TIMEOUT_US);
        if need_call && now >= retry_at {
            *link.session.lock().unwrap() = None;
            tcp = None;
            let pairing = may_pair && !connected_once;
            if queue.is_empty() {
                match &target {
                    Target::Address { tcp, udp } => {
                        queue.push_back((*tcp, *udp, tcp.ip().to_string()));
                    }
                    Target::Find => {
                        // A tray app is told to pair on purpose, so there a
                        // paired phone nearby is not taken instead.
                        let mut found = find(inner, search, !pairing, !keep_trying, connected_once);
                        // Where the phone last was, before any copies.
                        found.sort_by_key(|p| Some(SocketAddr::new(p.addr, p.port)) != last_good);
                        queue.extend(found.into_iter().map(|p| {
                            let a = SocketAddr::new(p.addr, p.port);
                            (a, a, p.name)
                        }));
                    }
                }
            }
            let Some((to, udp, label)) = queue.pop_front() else {
                retry_at = micros(clock) + search_every.as_micros() as i64;
                continue;
            };
            // Between retries the reason stays up instead of flickering.
            let retrying = matches!(inner.state.lock().unwrap().0, State::Retrying(_));
            if !connected_once && !retrying {
                inner.set(State::Calling(label));
            }
            let mut unanswered = false;
            let answer = dial(
                inner,
                to,
                me,
                &name,
                pairing,
                answer_within,
                &mut unanswered,
            );
            // Others announce themselves as the same phone: try them now.
            if let Err(e) = &answer
                && !queue.is_empty()
                && !unanswered
                && match e {
                    mic_link::Error::Refused(Refusal::NotPaired) => pairing,
                    mic_link::Error::Refused(Refusal::PairingRejected) => false,
                    _ => true,
                }
            {
                continue;
            }
            match answer {
                Ok(c) => {
                    if c.newly_paired {
                        // If saving fails the phone still works now; it asks
                        // to pair again next time.
                        let _ = store::save(c.session.peer_key, &c.session.peer.name);
                    }
                    let phone = c.session.peer.name.clone();
                    if hello.is_none() {
                        match start_receiver(inner, receiver_cfg.take(), udp, clock) {
                            Ok(socket) => hello = Some(socket),
                            Err(e) => {
                                inner.set(State::Failed(e.to_string()));
                                break;
                            }
                        }
                    }
                    *inner.state.lock().unwrap() = (State::Calling(phone.clone()), Some(phone));
                    *link.session.lock().unwrap() = Some(c.session);
                    tcp = Some(c.tcp);
                    queue.clear();
                    last_good = Some(to);
                    udp_to = Some(udp);
                    contact = micros(clock);
                    tries = 0;
                    next_hello = 0;
                    if connected_once {
                        inner.reconnects.fetch_add(1, Ordering::Relaxed);
                    }
                    connected_once = true;
                    continue;
                }
                // Someone else answered as the phone. The real one may still
                // come, so keep looking.
                Err(
                    e @ (mic_link::Error::Stranger
                    | mic_link::Error::Handshake
                    | mic_link::Error::Malformed
                    | mic_link::Error::Version(_)),
                ) if keep_trying && !pairing => {
                    if !connected_once {
                        inner.set(State::Retrying(match e {
                            mic_link::Error::Version(_) => e.to_string(),
                            _ => "another device answered as your phone and was not let in".into(),
                        }));
                    }
                    retry_at = micros(clock) + back_off(tries);
                    tries += 1;
                }
                Err(mic_link::Error::Refused(Refusal::NotPaired | Refusal::PairingRejected))
                    if keep_trying && !pairing =>
                {
                    inner.set(State::Forgotten);
                    break;
                }
                // The person pressed Pair here first. Keep asking until the
                // phone opens pairing; the code still has to be confirmed.
                Err(mic_link::Error::Refused(Refusal::NotPaired)) if keep_trying && pairing => {
                    inner.set(State::Retrying("on your phone, tap Pair a PC".into()));
                    retry_at = micros(clock) + 2_000_000;
                }
                Err(e @ (mic_link::Error::Io(_) | mic_link::Error::Refused(Refusal::Busy)))
                    if keep_trying && !connected_once && !unanswered =>
                {
                    let why = match e {
                        mic_link::Error::Io(_) => "cannot reach the phone",
                        _ => "the phone is busy with another PC",
                    };
                    inner.set(State::Retrying(why.into()));
                    retry_at = micros(clock) + back_off(tries);
                    tries += 1;
                }
                Err(e) if !connected_once => {
                    let why = match e {
                        _ if unanswered => {
                            "nobody answered the pairing request in time, so pairing stopped".into()
                        }
                        mic_link::Error::Io(_) => format!(
                            "cannot reach {}: is the phone app started, and on the same Wi-Fi?",
                            to.ip()
                        ),
                        e => e.to_string(),
                    };
                    inner.set(State::Failed(why));
                    break;
                }
                Err(mic_link::Error::Refused(Refusal::NotPaired | Refusal::PairingRejected)) => {
                    inner.set(State::Failed("the phone no longer recognises this PC (it was reset, or forgot this PC). Run connect again to pair".into()));
                    break;
                }
                Err(_) => {
                    retry_at = micros(clock) + back_off(tries);
                    tries += 1;
                }
            }
        }
        let has_session = link.session.lock().unwrap().is_some();
        let state = match fresh.map(|(s, _, _)| s) {
            Some(s) => match s.state {
                PhoneState::MicFailed => State::MicFailed,
                PhoneState::Live if s.muted => State::PhoneMuted,
                PhoneState::Live => State::Live,
            },
            None if !has_session && connected_once => State::Lost,
            None => inner.state.lock().unwrap().0.clone(),
        };
        inner.set(state);
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(tcp);
}

/// How long to wait before calling again, in microseconds.
fn back_off(tries: u32) -> i64 {
    [500_000, 1_000_000, 2_000_000]
        .get(tries as usize)
        .copied()
        .unwrap_or(5_000_000)
}

/// Looks for the phone. Empty when there is none to call yet.
fn find(
    inner: &Inner,
    search: fn(Duration) -> Result<Vec<Nearby>>,
    only_paired: bool,
    prefer_paired: bool,
    connected_once: bool,
) -> Vec<Nearby> {
    let found = search(Duration::from_secs(2)).unwrap_or_default();
    let picked = inner.picked.lock().unwrap().clone();
    match discover::group(&found, only_paired, prefer_paired, picked.as_deref()) {
        Group::Same(all) => return all,
        Group::Several(each) => inner.set(State::Several(
            each.into_iter()
                .map(|p| Candidate {
                    name: p.name,
                    fingerprint: p.fingerprint,
                })
                .collect(),
        )),
        Group::None if connected_once => inner.set(State::Lost),
        Group::None => inner.set(State::Searching),
    }
    vec![]
}

/// Opens the receiver on a fresh socket the phone can reach. Returns a copy
/// of the socket for sending Hellos.
fn start_receiver(
    inner: &Inner,
    cfg: Option<ReceiverConfig>,
    phone: SocketAddr,
    clock: Instant,
) -> Result<UdpSocket> {
    let mut cfg = cfg.ok_or("the receiver was already started")?;
    cfg.effects = inner.effects.lock().unwrap().0;
    let local = if phone.ip().is_loopback() {
        "127.0.0.1:0"
    } else {
        "0.0.0.0:0"
    };
    // Unconnected, so a phone that moves is still heard; every packet must
    // still open with the current session.
    let socket = UdpSocket::bind(local)?;
    let hello = socket.try_clone()?;
    let (receiver, controls, started) =
        Receiver::start(cfg, socket, clock, Some(inner.link.clone()))?;
    receiver.set_muted(inner.muted.load(Ordering::Relaxed));
    *inner.receiver.lock().unwrap() = Some(receiver);
    *inner.controls.lock().unwrap() = Some(controls);
    *inner.started.lock().unwrap() = Some(started);
    Ok(hello)
}

/// Calls the phone. A pairing code is shown through the state and waits for
/// `answer_pairing`, at most `within`.
fn dial(
    inner: &Inner,
    to: SocketAddr,
    me: &Identity,
    name: &str,
    may_pair: bool,
    within: Duration,
    unanswered: &mut bool,
) -> mic_link::Result<mic_link::Connected> {
    let phones = store::phones().unwrap_or_default();
    let known = std::cell::Cell::new(false);
    let result = mic_link::dial_until(
        to,
        me,
        name,
        |k| {
            known.set(phones.iter().any(|p| &p.key == k));
            known.get()
        },
        |code, phone| {
            if !may_pair {
                return false;
            }
            *inner.answer.lock().unwrap() = None;
            inner.set(State::Pairing {
                phone: phone.into(),
                code: mic_link::show_code(code),
            });
            let until = Instant::now() + within;
            let mut answer = inner.answer.lock().unwrap();
            loop {
                if let Some(yes) = *answer {
                    if yes {
                        inner.set(State::Calling(phone.into()));
                    }
                    return yes;
                }
                let left = until.saturating_duration_since(Instant::now());
                if inner.stopping() || left.is_zero() {
                    *unanswered = !inner.stopping();
                    return false;
                }
                answer = inner.answered.wait_timeout(answer, left).unwrap().0;
            }
        },
        &inner.stop,
    );
    match result {
        // Without pairing, nothing an unknown device says counts, not even a
        // refusal: it would make this PC give up on the real phone.
        Err(mic_link::Error::Refused(_)) if !may_pair && !known.get() => {
            Err(mic_link::Error::Stranger)
        }
        r => r,
    }
}
