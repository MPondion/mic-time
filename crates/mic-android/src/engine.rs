//! Waits for a paired PC, then captures, encodes, seals and sends. No Android
//! code here, so it is tested on the PC with a fake microphone.
//!
//! Two threads: [`serve`] answers TCP connections (handshake, pairing) and
//! records the one active session in the [`Door`]; [`run`] handles the
//! sealed UDP probes and sends the audio.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

use mic_codec::Encoder;
use mic_core::packet::{AudioPacket, MAX_AUDIO, MAX_PACKET};
use mic_link::{
    Control, Deadline, Error as LinkError, Identity, Intro, MAX_DATAGRAM, Refusal, Session,
};
use mic_net::{Hello, PhoneState, Settings, Status, TIMEOUT_US, is_local};

/// Half a second. Normally holds only a few milliseconds.
const QUEUE: usize = 24_000;

/// Opus effort on the phone. 5 instead of the default 10: measured on the A54 as 2 to 3 points
/// of one core less, same packet size, no added delay.
pub const OPUS_COMPLEXITY: u8 = 5;
/// After the microphone fails, wait this long before trying again.
const RETRY_US: i64 = 1_000_000;

/// Filled by the microphone callback, which must never wait.
pub struct Sink {
    pub samples: rtrb::Producer<f32>,
    pub tap: Arc<Tap>,
    pub engine: Thread,
    /// Samples in one frame: the engine is woken when one is complete.
    pub frame: usize,
}

/// Whether going from `before` to `after` queued samples completed a frame.
pub fn wake_due(before: usize, after: usize, frame: usize) -> bool {
    frame == 0 || after / frame > before / frame
}

#[derive(Default)]
pub struct Tap {
    /// Age of the newest sample when it reached us.
    pub delay_us: AtomicU32,
    /// Samples thrown away because the sender fell behind.
    pub dropped: AtomicU64,
    /// The system took the microphone away.
    pub failed: AtomicBool,
}

impl Sink {
    pub fn push(&mut self, audio: &[f32]) {
        let before = self.samples.buffer().capacity() - self.samples.slots();
        let n = audio.len().min(self.samples.slots());
        if let Ok(mut chunk) = self.samples.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let split = a.len();
            a.copy_from_slice(&audio[..split]);
            b.copy_from_slice(&audio[split..n]);
            chunk.commit_all();
        }
        if n < audio.len() {
            let lost = (audio.len() - n) as u64;
            self.tap.dropped.fetch_add(lost, Ordering::Relaxed);
        }
        // Waking costs a system call; the microphone may call every 2 ms.
        if wake_due(before, before + n, self.frame) {
            self.engine.unpark();
        }
    }
}

pub trait Microphone: Send + 'static {
    /// Closes the microphone when dropped. Never leaves the engine thread.
    type Open;
    /// Returns the open microphone and a description of what the phone gave us.
    fn open(&self, sink: Sink) -> Result<(Self::Open, String), String>;
}

/// What the app shows and controls.
#[derive(Default)]
pub struct Shared {
    pub stop: AtomicBool,
    pub muted: AtomicBool,
    pub sent: AtomicU64,
    pub dropped: AtomicU64,
    pub mic_delay_us: AtomicU32,
    /// Loudest sample since last asked, as `f32` bits.
    peak: AtomicU32,
    pub view: Mutex<View>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct View {
    pub live: bool,
    /// Name of the connected PC.
    pub peer: String,
    pub mic: String,
    pub error: String,
}

impl Shared {
    fn add_peak(&self, p: f32) {
        // Bits of non-negative floats sort like the floats themselves.
        self.peak.fetch_max(p.to_bits(), Ordering::Relaxed);
    }

    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }
}

struct Live<M: Microphone> {
    _mic: M::Open,
    tap: Arc<Tap>,
    samples: rtrb::Consumer<f32>,
    settings: Settings,
    encoder: Encoder,
    pcm: Vec<f32>,
    previous: Vec<u8>,
}

impl<M: Microphone> Live<M> {
    fn start(mic: &M, settings: Settings) -> Result<(Self, String), String> {
        let encoder = Encoder::with_complexity(settings.quality, settings.frame, OPUS_COMPLEXITY)
            .map_err(|e| e.message().to_string())?;
        let (producer, samples) = rtrb::RingBuffer::new(QUEUE);
        let tap = Arc::new(Tap::default());
        let (open, about) = mic.open(Sink {
            samples: producer,
            tap: tap.clone(),
            engine: std::thread::current(),
            frame: settings.frame.samples(),
        })?;
        let live = Self {
            _mic: open,
            tap,
            samples,
            settings,
            encoder,
            pcm: vec![0.0; settings.frame.samples()],
            previous: Vec::with_capacity(MAX_AUDIO),
        };
        Ok((live, about))
    }

    fn frame_ready(&self) -> bool {
        self.samples.slots() >= self.pcm.len()
    }

    /// Takes one frame of sound and turns it into a packet.
    fn packet(&mut self, seq: u32, shared: &Shared, wire: &mut [u8; MAX_PACKET]) -> Option<usize> {
        let chunk = self.samples.read_chunk(self.pcm.len()).ok()?;
        let (a, b) = chunk.as_slices();
        self.pcm[..a.len()].copy_from_slice(a);
        self.pcm[a.len()..].copy_from_slice(b);
        chunk.commit_all();
        if shared.muted.load(Ordering::Relaxed) {
            self.pcm.fill(0.0);
        }
        shared.add_peak(self.pcm.iter().fold(0.0, |m, s| m.max(s.abs())));

        let mut audio = [0; MAX_AUDIO];
        let len = self.encoder.encode(&self.pcm, &mut audio).ok()?;
        let repeat = self.settings.repeat && !self.previous.is_empty();
        let size = AudioPacket {
            codec: self.settings.quality.codec(),
            frame: self.settings.frame,
            seq,
            capture_time: seq.wrapping_mul(self.pcm.len() as u32),
            audio: &audio[..len],
            previous: repeat.then_some(&self.previous[..]),
        }
        .write(wire)
        .ok();
        self.previous.clear();
        self.previous.extend_from_slice(&audio[..len]);
        size
    }
}

/// A PC saved after pairing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub key: [u8; 32],
    pub name: String,
}

/// How long pairing stays open after the person asks for it.
pub const PAIRING_OPEN: Duration = Duration::from_secs(120);
use mic_link::ANSWER_WITHIN;
/// Failed pairings before pairing closes by itself.
const MAX_FAILED: u32 = 3;
/// A stranger gets this long to finish the handshake.
const HANDSHAKE_WITHIN: Duration = Duration::from_secs(5);
/// Connections still in their handshake at once. More are closed straight
/// away, so a flood cannot use up the phone's threads.
const MAX_WAITING: usize = 32;

#[derive(Default)]
struct Pairing {
    open_until: Option<Instant>,
    failures: u32,
    /// The code on screen and the PC it belongs to.
    code: Option<(u32, String)>,
    answer: Option<bool>,
    /// One pairing at a time, so one "it matches" can only ever pair one PC.
    in_progress: bool,
}

/// Everything the app shows except levels and counts, to tell when it changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    view: View,
    muted: bool,
    pairing: PairView,
    known: Vec<([u8; 32], String)>,
}

pub fn shown(shared: &Shared, door: &Door) -> Shown {
    Shown {
        view: shared.view.lock().unwrap().clone(),
        muted: shared.muted.load(Ordering::Relaxed),
        pairing: door.pair_view(),
        known: door.known().into_iter().map(|s| (s.key, s.name)).collect(),
    }
}

/// Counts changes in what is shown, compared on each call.
#[derive(Default)]
pub struct Changes(Mutex<(Option<Shown>, u64)>);

impl Changes {
    pub fn count(&self, now: Shown) -> u64 {
        let mut seen = self.0.lock().unwrap();
        if seen.0.as_ref() != Some(&now) {
            seen.0 = Some(now);
            seen.1 += 1;
        }
        seen.1
    }
}

/// Ends the pairing in progress however `pair` returns.
struct PairingTurn<'a>(&'a Door);

impl Drop for PairingTurn<'_> {
    fn drop(&mut self) {
        let mut p = self.0.pairing.lock().unwrap();
        p.in_progress = false;
        p.code = None;
    }
}

/// A connected PC that has said nothing for this long no longer keeps others out.
const GONE_AFTER: Duration = Duration::from_micros(TIMEOUT_US as u64);

struct Active {
    session: Session,
    key: [u8; 32],
    name: String,
    id: u64,
    /// When it connected or last said hello.
    seen: Instant,
}

/// Who may connect, and who is connected. Shared by both engine threads and the app.
pub struct Door {
    identity: Identity,
    name: String,
    known: Mutex<Vec<Saved>>,
    pairing: Mutex<Pairing>,
    active: Mutex<Option<Active>>,
    next_id: AtomicU64,
    waiting: AtomicUsize,
}

/// What the pairing screen shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PairView {
    pub open: bool,
    /// Six digits to compare, and the PC asking.
    pub code: Option<(u32, String)>,
    /// The person said it matches; the PC has not confirmed yet.
    pub waiting_for_pc: bool,
}

impl Door {
    pub fn new(identity: Identity, name: &str, known: Vec<Saved>) -> Self {
        Door {
            identity,
            name: name.into(),
            known: Mutex::new(known),
            pairing: Mutex::new(Pairing::default()),
            active: Mutex::new(None),
            next_id: AtomicU64::new(1),
            waiting: AtomicUsize::new(0),
        }
    }

    pub fn open_pairing(&self) {
        let mut p = self.pairing.lock().unwrap();
        // Reopening must not let a second pairing start beside a running one.
        *p = Pairing {
            open_until: Some(Instant::now() + PAIRING_OPEN),
            in_progress: p.in_progress,
            code: p.code.take(),
            ..Pairing::default()
        };
    }

    pub fn close_pairing(&self) {
        let mut p = self.pairing.lock().unwrap();
        p.open_until = None;
        p.answer = Some(false);
    }

    /// The person's verdict on `code`. Ignored if another code has taken its
    /// place meanwhile: a yes counts only for the digits they compared.
    pub fn answer(&self, code: u32, matches: bool) {
        let mut p = self.pairing.lock().unwrap();
        if p.code.as_ref().is_some_and(|c| c.0 == code) {
            p.answer = Some(matches);
        }
    }

    pub fn pair_view(&self) -> PairView {
        let p = self.pairing.lock().unwrap();
        PairView {
            open: p.open_until.is_some_and(|t| Instant::now() < t),
            code: p.code.clone(),
            waiting_for_pc: p.code.is_some() && p.answer == Some(true),
        }
    }

    pub fn known(&self) -> Vec<Saved> {
        self.known.lock().unwrap().clone()
    }

    /// Forgets a PC and drops its connection if it has one.
    pub fn forget(&self, key: &[u8; 32]) {
        self.known.lock().unwrap().retain(|s| &s.key != key);
        let mut active = self.active.lock().unwrap();
        if active.as_ref().is_some_and(|a| &a.key == key) {
            *active = None;
        }
    }

    pub fn fingerprint(&self) -> String {
        mic_link::fingerprint(&self.identity.public)
    }

    fn knows(&self, key: &[u8; 32]) -> bool {
        self.known.lock().unwrap().iter().any(|s| &s.key == key)
    }

    fn pairing_open(&self) -> bool {
        self.pair_view().open
    }

    fn failed_pairing(&self) -> Refusal {
        let mut p = self.pairing.lock().unwrap();
        p.code = None;
        p.failures += 1;
        if p.failures >= MAX_FAILED {
            p.open_until = None;
            Refusal::PairingClosed
        } else {
            Refusal::PairingRejected
        }
    }
}

/// Answers PCs on `listener` until `shared.stop`. One connection at a time
/// gets audio; a new connection from the same PC replaces its old one.
pub fn serve(listener: TcpListener, door: Arc<Door>, shared: Arc<Shared>) {
    let _ = listener.set_nonblocking(true);
    while !shared.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, from)) if is_local(from.ip()) => {
                if door.waiting.fetch_add(1, Ordering::AcqRel) >= MAX_WAITING {
                    door.waiting.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let (door, shared) = (door.clone(), shared.clone());
                let _ = std::thread::Builder::new()
                    .name("mic-door".into())
                    .spawn(move || {
                        if let Err(e) = welcome(stream, &door, &shared) {
                            // A stranger's failed attempt is not worth showing.
                            if !matches!(
                                e,
                                LinkError::Io(_) | LinkError::Handshake | LinkError::Malformed
                            ) {
                                shared.view.lock().unwrap().error = e.to_string();
                            }
                        }
                    });
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn welcome(tcp: TcpStream, door: &Door, shared: &Shared) -> Result<(), LinkError> {
    let mut counted = true;
    let r = welcome_counted(tcp, door, shared, &mut counted);
    if counted {
        door.waiting.fetch_sub(1, Ordering::AcqRel);
    }
    r
}

fn welcome_counted(
    mut tcp: TcpStream,
    door: &Door,
    shared: &Shared,
    counted: &mut bool,
) -> Result<(), LinkError> {
    tcp.set_nonblocking(false)?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(HANDSHAKE_WITHIN))?;
    let intro = Intro {
        version: mic_link::VERSION,
        name: door.name.clone(),
        session: random_u32(),
    };
    let mut hurry = Deadline::new(&mut tcp, HANDSHAKE_WITHIN, &shared.stop);
    let mut s = mic_link::accept(&mut hurry, &door.identity, &intro)?;
    let knows_me = match s.recv_control(&mut hurry)? {
        Control::Hello { knows_you } => knows_you,
        _ => return Err(LinkError::Malformed),
    };
    tcp.set_read_timeout(Some(HANDSHAKE_WITHIN))?;
    let key = s.peer_key;
    let busy = |door: &Door| {
        let a = door.active.lock().unwrap();
        // One that lost power never says goodbye, but its hellos stop.
        a.as_ref()
            .is_some_and(|a| a.key != key && a.seen.elapsed() < GONE_AFTER)
    };
    if busy(door) {
        s.send_control(&mut tcp, Control::Refuse(Refusal::Busy))?;
        return Err(LinkError::Refused(Refusal::Busy));
    }
    if !(knows_me && door.knows(&key)) {
        if !door.pairing_open() {
            s.send_control(&mut tcp, Control::Refuse(Refusal::NotPaired))?;
            return Err(LinkError::Refused(Refusal::NotPaired));
        }
        pair(&mut s, &mut tcp, door, shared)?;
    }
    if busy(door) {
        s.send_control(&mut tcp, Control::Refuse(Refusal::Busy))?;
        return Err(LinkError::Refused(Refusal::Busy));
    }
    s.send_control(&mut tcp, Control::Welcome)?;
    // Past the handshake: no longer counts towards MAX_WAITING.
    door.waiting.fetch_sub(1, Ordering::AcqRel);
    *counted = false;
    let id = door.next_id.fetch_add(1, Ordering::Relaxed);
    let name = s.peer.name.clone();
    *door.active.lock().unwrap() = Some(Active {
        session: s,
        key,
        name,
        id,
        seen: Instant::now(),
    });
    shared.view.lock().unwrap().error.clear();
    // The connection stays open while the PC is connected. Its end, or a
    // forgotten PC, ends the session.
    tcp.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut byte = [0; 1];
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        let still = door
            .active
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|a| a.id == id);
        if !still {
            break;
        }
        match std::io::Read::read(&mut tcp, &mut byte) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    let mut active = door.active.lock().unwrap();
    if active.as_ref().is_some_and(|a| a.id == id) {
        *active = None;
    }
    Ok(())
}

/// Says no to a PC that may have sent its yes already. Closing with that
/// unread would reset the connection and lose the no, so first wait a moment
/// for the PC to hang up.
fn refuse(
    s: &mut Session,
    tcp: &mut TcpStream,
    why: Refusal,
    shared: &Shared,
) -> Result<(), LinkError> {
    s.send_control(tcp, Control::Refuse(why))?;
    let _ = tcp.shutdown(std::net::Shutdown::Write);
    let mut rest = Deadline::new(tcp, Duration::from_secs(1), &shared.stop);
    let _ = std::io::copy(&mut rest, &mut std::io::sink());
    Ok(())
}

fn pair(
    s: &mut Session,
    tcp: &mut TcpStream,
    door: &Door,
    shared: &Shared,
) -> Result<(), LinkError> {
    {
        let mut p = door.pairing.lock().unwrap();
        if p.in_progress {
            drop(p);
            s.send_control(tcp, Control::Refuse(Refusal::Busy))?;
            return Err(LinkError::Refused(Refusal::Busy));
        }
        p.in_progress = true;
    }
    let _turn = PairingTurn(door);
    s.send_control(tcp, Control::PairBegin)?;
    let mut hurry = Deadline::new(tcp, HANDSHAKE_WITHIN, &shared.stop);
    let code = match mic_link::pair_as_phone(s, &mut hurry) {
        Ok(c) => c,
        Err(e) => {
            door.failed_pairing();
            return Err(e);
        }
    };
    let closed = {
        let mut p = door.pairing.lock().unwrap();
        // Closed by the person meanwhile: show no code any more.
        let closed = p.open_until.is_none();
        if !closed {
            p.code = Some((code, s.peer.name.clone()));
            p.answer = None;
        }
        closed
    };
    if closed {
        refuse(s, tcp, Refusal::PairingClosed, shared)?;
        return Err(LinkError::Refused(Refusal::PairingClosed));
    }
    // An earlier refusal no longer applies once a pairing is under way.
    shared.view.lock().unwrap().error.clear();
    let asked = Instant::now();
    let yes = loop {
        if let Some(a) = door.pairing.lock().unwrap().answer {
            break a;
        }
        if asked.elapsed() > ANSWER_WITHIN || shared.stop.load(Ordering::Relaxed) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if !yes {
        let why = door.failed_pairing();
        refuse(s, tcp, why, shared)?;
        return Err(LinkError::Refused(Refusal::PairingRejected));
    }
    s.send_control(tcp, Control::Confirm)?;
    let mut person = Deadline::new(tcp, ANSWER_WITHIN + HANDSHAKE_WITHIN, &shared.stop);
    match s.recv_control(&mut person)? {
        Control::Confirm => {}
        Control::Refuse(r) => {
            door.failed_pairing();
            return Err(LinkError::Refused(r));
        }
        _ => return Err(LinkError::Malformed),
    }
    let saved = Saved {
        key: s.peer_key,
        name: s.peer.name.clone(),
    };
    let mut known = door.known.lock().unwrap();
    known.retain(|k| k.key != saved.key);
    known.push(saved);
    // One PC per opening.
    *door.pairing.lock().unwrap() = Pairing::default();
    Ok(())
}

fn random_u32() -> u32 {
    getrandom::u32().expect("the system random number source failed")
}

struct Engine<'a, M: Microphone> {
    socket: &'a UdpSocket,
    mic: &'a M,
    shared: &'a Shared,
    door: &'a Door,
    clock: Instant,
    /// Where audio goes, when the PC last said hello, and its session.
    peer: Option<(SocketAddr, i64, u64)>,
    live: Option<Live<M>>,
    next_seq: u32,
    retry_at: i64,
}

/// Runs until `shared.stop`. The microphone is open only while a PC is connected.
pub fn run<M: Microphone>(socket: &UdpSocket, mic: &M, shared: &Shared, door: &Door) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
    let mut engine = Engine {
        socket,
        mic,
        shared,
        door,
        clock: Instant::now(),
        peer: None,
        live: None,
        next_seq: 0,
        retry_at: 0,
    };
    let mut data = [0; MAX_DATAGRAM];
    while !shared.stop.load(Ordering::Relaxed) {
        // Waiting: this sleeps in recv. Live: it only empties the inbox.
        while let Ok((len, from)) = socket.recv_from(&mut data) {
            engine.datagram(&data[..len], from);
            if shared.stop.load(Ordering::Relaxed) {
                return;
            }
        }
        if engine.live.is_some() {
            engine.send_ready();
            // The microphone callback wakes us when sound arrives.
            std::thread::park_timeout(Duration::from_millis(20));
        }
    }
}

impl<M: Microphone> Engine<'_, M> {
    fn now(&self) -> i64 {
        self.clock.elapsed().as_micros() as i64
    }

    fn datagram(&mut self, data: &[u8], from: SocketAddr) {
        if !is_local(from.ip()) {
            return;
        }
        let (hello, id, name) = {
            let mut active = self.door.active.lock().unwrap();
            let Some(a) = active.as_mut() else { return };
            if mic_link::session_of(data) != Some(a.session.session) {
                return;
            }
            let mut buf = [0; MAX_DATAGRAM];
            let Some(hello) = a.session.open(data, &mut buf).and_then(Hello::parse) else {
                return;
            };
            a.seen = Instant::now();
            (hello, a.id, a.name.clone())
        };
        if self.peer.is_some_and(|(_, _, old)| old != id) {
            self.close(None);
        }
        self.peer = Some((from, self.now(), id));
        self.open(hello.settings, &name);
        let state = if self.live.is_some() {
            PhoneState::Live
        } else {
            PhoneState::MicFailed
        };
        let delay = self
            .live
            .as_ref()
            .map_or(0, |l| l.tap.delay_us.load(Ordering::Relaxed));
        self.shared.mic_delay_us.store(delay, Ordering::Relaxed);
        let status = Status {
            state,
            muted: self.shared.muted.load(Ordering::Relaxed),
            stamp: hello.stamp,
            mic_delay_us: delay,
        };
        self.send(&status.write());
    }

    /// Seals and sends to the PC, if its session is still the active one.
    fn send(&self, inner: &[u8]) -> bool {
        let Some((to, _, id)) = self.peer else {
            return false;
        };
        let mut wire = [0; MAX_DATAGRAM];
        let size = {
            let mut active = self.door.active.lock().unwrap();
            match active.as_mut() {
                Some(a) if a.id == id => a.session.seal(inner, &mut wire).ok(),
                _ => return false,
            }
        };
        if let Some(n) = size {
            let _ = self.socket.send_to(&wire[..n], to);
        }
        true
    }

    fn open(&mut self, settings: Settings, pc: &str) {
        if self.live.as_ref().is_some_and(|l| l.settings != settings) {
            self.close(None);
        }
        if self.live.is_some() || self.now() < self.retry_at {
            return;
        }
        match Live::start(self.mic, settings) {
            Ok((live, about)) => {
                // Frame numbers follow real time, so a break looks like lost
                // packets to the PC and adds no delay.
                let t = (self.now() / settings.frame.micros()) as u32;
                self.next_seq = self.next_seq.max(t);
                self.live = Some(live);
                let _ = self.socket.set_nonblocking(true);
                let mut view = self.shared.view.lock().unwrap();
                view.live = true;
                view.peer = pc.into();
                view.mic = about;
                view.error.clear();
            }
            Err(e) => {
                self.retry_at = self.now() + RETRY_US;
                self.shared.view.lock().unwrap().error = e;
            }
        }
    }

    fn close(&mut self, error: Option<&str>) {
        self.live = None;
        let _ = self.socket.set_nonblocking(false);
        let mut view = self.shared.view.lock().unwrap();
        view.live = false;
        view.peer.clear();
        if let Some(e) = error {
            view.error = e.into();
        }
    }

    fn send_ready(&mut self) {
        let now = self.now();
        let Some(live) = &mut self.live else { return };
        if live.tap.failed.load(Ordering::Relaxed) {
            self.retry_at = now + RETRY_US;
            return self.close(Some("The phone took the microphone away"));
        }
        if self
            .peer
            .is_none_or(|(_, seen, _)| now - seen >= TIMEOUT_US)
        {
            self.peer = None;
            return self.close(None);
        }
        let mut wire = [0; MAX_PACKET];
        let mut gone = false;
        loop {
            let (shared, seq) = (self.shared, self.next_seq);
            let Some(live) = self.live.as_mut().filter(|l| l.frame_ready()) else {
                break;
            };
            let size = live.packet(seq, shared, &mut wire);
            self.next_seq = seq.wrapping_add(1);
            if let Some(size) = size {
                if !self.send(&wire[..size]) {
                    gone = true;
                    break;
                }
                shared.sent.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(live) = &self.live {
            let dropped = live.tap.dropped.swap(0, Ordering::Relaxed);
            self.shared.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        if gone {
            // The PC disconnected or was forgotten.
            self.peer = None;
            self.close(None);
        }
    }
}
