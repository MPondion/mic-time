//! What the Android app calls. UniFFI generates the Kotlin side.

pub mod engine;

#[cfg(target_os = "android")]
mod aaudio;

use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use engine::{Changes, Door, Saved, Shared};
use mic_link::Identity;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum StartError {
    Failed(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let StartError::Failed(why) = self;
        f.write_str(why)
    }
}

impl std::error::Error for StartError {}

fn failed(why: impl std::fmt::Display) -> StartError {
    StartError::Failed(why.to_string())
}

/// A PC this phone has paired with. The app stores the list.
#[derive(uniffi::Record, Clone)]
pub struct SavedPc {
    /// Its public key, 32 bytes. Not secret.
    pub key: Vec<u8>,
    pub name: String,
    /// Short readable form of the key, like "3F-A0-12-9C".
    pub fingerprint: String,
}

/// A new identity for this phone: 64 secret bytes. Store them encrypted
/// (Android Keystore) and pass them to [`PhoneMic::start`] every time.
#[uniffi::export]
pub fn generate_identity() -> Vec<u8> {
    Identity::generate().to_bytes().to_vec()
}

#[derive(uniffi::Record)]
pub struct Snapshot {
    /// The microphone is open and a PC is listening.
    pub live: bool,
    /// Name of the connected PC.
    pub peer: String,
    /// How the phone opened the microphone.
    pub mic: String,
    pub error: String,
    pub muted: bool,
    /// Loudest sample since the last snapshot, 0 to 1.
    pub peak: f32,
    pub packets_sent: u64,
    pub samples_dropped: u64,
    pub mic_delay_us: u32,
    /// New PCs may pair right now.
    pub pairing_open: bool,
    /// Six digits to compare with the PC, like "123 456". Empty when none.
    pub pair_code: String,
    /// The PC asking to pair.
    pub pair_with: String,
    /// "It matches" was tapped; waiting for the person at the PC.
    pub pair_waiting: bool,
}

#[derive(uniffi::Object)]
pub struct PhoneMic {
    shared: Arc<Shared>,
    door: Arc<Door>,
    changes: Changes,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

#[uniffi::export]
impl PhoneMic {
    /// Starts waiting for a paired PC. The microphone stays closed until one connects.
    /// `identity` comes from [`generate_identity`]; `name` is shown on the PC.
    #[uniffi::constructor]
    pub fn start(
        identity: Vec<u8>,
        name: String,
        saved: Vec<SavedPc>,
    ) -> Result<Arc<Self>, StartError> {
        let identity: [u8; 64] = identity
            .try_into()
            .map_err(|_| failed("The saved identity is damaged"))?;
        let known = saved
            .into_iter()
            .filter_map(|s| {
                Some(Saved {
                    key: s.key.try_into().ok()?,
                    name: s.name,
                })
            })
            .collect();
        let port = mic_link::PORT;
        let busy = |e: std::io::Error| failed(format!("Port {port} is not available: {e}"));
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(busy)?;
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(busy)?;
        let shared = Arc::new(Shared::default());
        let door = Arc::new(Door::new(Identity::from_bytes(&identity), &name, known));
        let engine = {
            let (shared, door) = (shared.clone(), door.clone());
            std::thread::Builder::new()
                .name("mic-engine".into())
                .spawn(move || listen(&socket, &shared, &door))
                .map_err(failed)?
        };
        let doorman = {
            let (shared, door) = (shared.clone(), door.clone());
            std::thread::Builder::new()
                .name("mic-doorman".into())
                .spawn(move || engine::serve(listener, door, shared))
                .map_err(failed)?
        };
        Ok(Arc::new(Self {
            shared,
            door,
            changes: Changes::default(),
            threads: Mutex::new(vec![engine, doorman]),
        }))
    }

    /// Lets a new PC pair for two minutes.
    pub fn open_pairing(&self) {
        self.shared.view.lock().unwrap().error.clear();
        self.door.open_pairing();
    }

    pub fn close_pairing(&self) {
        self.door.close_pairing();
    }

    /// The person compared `code`, as the snapshot showed it: true if it
    /// matches. Ignored if that code is no longer the current one.
    pub fn answer_pairing(&self, code: String, matches: bool) {
        if let Some((c, _)) = self.door.pair_view().code
            && mic_link::show_code(c) == code
        {
            self.door.answer(c, matches);
        }
    }

    /// Every paired PC, including one paired just now. Save this list.
    pub fn saved_pcs(&self) -> Vec<SavedPc> {
        self.door
            .known()
            .into_iter()
            .map(|s| SavedPc {
                fingerprint: mic_link::fingerprint(&s.key),
                key: s.key.to_vec(),
                name: s.name,
            })
            .collect()
    }

    pub fn forget_pc(&self, key: Vec<u8>) {
        if let Ok(key) = key.try_into() {
            self.door.forget(&key);
        }
    }

    /// This phone's own fingerprint, to compare in the PC's list.
    pub fn fingerprint(&self) -> String {
        self.door.fingerprint()
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    /// Goes up whenever the snapshot or the saved PCs change in a way worth
    /// redrawing: not for levels, packet counts or delay. Cheap to call often.
    pub fn changes(&self) -> u64 {
        self.changes.count(engine::shown(&self.shared, &self.door))
    }

    /// Loudest sample since last asked, 0 to 1, without a full snapshot.
    pub fn level(&self) -> f32 {
        self.shared.take_peak()
    }

    pub fn snapshot(&self) -> Snapshot {
        let v = self.shared.view.lock().unwrap().clone();
        let pair = self.door.pair_view();
        let (pair_code, pair_with) = pair
            .code
            .map(|(c, pc)| (mic_link::show_code(c), pc))
            .unwrap_or_default();
        Snapshot {
            live: v.live,
            peer: v.peer,
            mic: v.mic,
            error: v.error,
            muted: self.shared.muted.load(Ordering::Relaxed),
            peak: self.shared.take_peak(),
            packets_sent: self.shared.sent.load(Ordering::Relaxed),
            samples_dropped: self.shared.dropped.load(Ordering::Relaxed),
            mic_delay_us: self.shared.mic_delay_us.load(Ordering::Relaxed),
            pairing_open: pair.open,
            pair_code,
            pair_with,
            pair_waiting: pair.waiting_for_pc,
        }
    }

    /// Closes the microphone and the network port before returning.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.door.close_pairing();
        for t in self.threads.lock().unwrap().drain(..) {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

impl Drop for PhoneMic {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Marks the packets as voice (DSCP EF), so the phone's Wi-Fi sends them ahead
/// of downloads. Only a request: networks that ignore it work as before.
#[cfg(target_os = "android")]
fn voice_first(socket: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let tos: libc::c_int = 0xB8;
    // SAFETY: the socket is open, and the pointer and size describe `tos`.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_TOS,
            (&raw const tos).cast(),
            size_of_val(&tos) as libc::socklen_t,
        )
    };
}

#[cfg(target_os = "android")]
fn listen(socket: &UdpSocket, shared: &Shared, door: &Door) {
    // SAFETY: plain system call on this thread. If refused, we run at normal priority.
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, -16) };
    voice_first(socket);
    engine::run(socket, &aaudio::PhoneMicrophone, shared, door);
}

#[cfg(not(target_os = "android"))]
fn listen(socket: &UdpSocket, shared: &Shared, door: &Door) {
    struct NoMicrophone;
    impl engine::Microphone for NoMicrophone {
        type Open = ();
        fn open(&self, _: engine::Sink) -> Result<((), String), String> {
            Err("Only Android has a microphone here".into())
        }
    }
    engine::run(socket, &NoMicrophone, shared, door);
}
