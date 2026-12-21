//! The secure link between phone and PC.
//!
//! 1. The PC opens TCP to the phone and they run the Noise XX handshake
//!    ([`connect`] and [`accept`]). Each learns the other's long-term key.
//! 2. Over that TCP connection they exchange encrypted [`Control`] messages:
//!    the PC says whether it knows the phone, the phone answers with
//!    `Welcome`, `PairBegin` or `Refuse`.
//! 3. Pairing ([`pair_as_pc`], [`pair_as_phone`]) gives both sides the same
//!    six digits, which the people compare and confirm.
//! 4. Audio and probes travel over UDP, sealed with [`Session::seal`] and
//!    checked with [`Session::open`]: encrypted, authenticated, never replayed.
//!
//! Everything here reads untrusted bytes and must never panic on them.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{Read, Write};

use blake2::{Blake2s256, Digest};
use snow::{Builder, HandshakeState, StatelessTransportState};

pub const NOISE: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// Raised when either side changes this protocol incompatibly.
pub const VERSION: u8 = 1;
/// TCP port the phone listens on. UDP uses the same number.
pub const PORT: u16 = 47_801;
/// What the phone announces on the local network (mDNS / DNS-SD), with TXT
/// properties `id` (its fingerprint) and `v` (this protocol version).
pub const SERVICE: &str = "_mictime._tcp";
/// How long each person has to compare the pairing codes. Both sides give up
/// after this, so neither is left waiting for an answer that cannot come.
pub const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);
/// Datagrams stay below this so they are never split by the network.
pub const MAX_DATAGRAM: usize = 1_200;
const TAG: usize = 16;
/// Kind, session and counter, sent in the clear but authenticated.
const CLEAR: usize = 13;
pub const OVERHEAD: usize = CLEAR + TAG;
/// The most a sealed datagram can carry.
pub const MAX_INNER: usize = MAX_DATAGRAM - OVERHEAD;
const KIND_SEALED: u8 = 0x5E;
/// Control messages use counters with the top bit set, UDP packets never do,
/// so the two never reuse a nonce under the same key.
const CONTROL: u64 = 1 << 63;
const MAX_FRAME: usize = 1_024;
pub const MAX_NAME: usize = 64;
/// How many recent packets the replay check remembers.
const WINDOW: usize = 1_024;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The handshake failed: wrong protocol, tampering, or not our app.
    Handshake,
    /// The other side speaks a version we do not.
    Version(u8),
    /// Bytes that do not make sense.
    Malformed,
    Refused(Refusal),
    /// The pairing reveal did not match its commitment: someone in the middle.
    Mismatch,
    /// A phone this PC never paired with tried to connect without pairing.
    Stranger,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "connection: {e}"),
            Error::Handshake => write!(f, "secure handshake failed"),
            Error::Version(v) => write!(
                f,
                "the other side uses protocol version {v}, this uses {VERSION}: update both apps"
            ),
            Error::Malformed => write!(f, "received damaged or unexpected data"),
            Error::Refused(r) => write!(f, "refused: {r}"),
            Error::Mismatch => write!(f, "pairing check failed: someone may be interfering"),
            Error::Stranger => write!(
                f,
                "a device that was never paired answered as your phone, so it was not let in"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<snow::Error> for Error {
    fn from(_: snow::Error) -> Self {
        Error::Handshake
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The phone does not know this PC and pairing is not open.
    NotPaired,
    /// Another PC is connected.
    Busy,
    /// A person said the codes did not match.
    PairingRejected,
    /// Too many failed pairings: start pairing again on the phone.
    PairingClosed,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NotPaired => "this PC is not paired: open pairing on the phone first",
            Refusal::Busy => "the phone is connected to another PC",
            Refusal::PairingRejected => "the codes were not confirmed",
            Refusal::PairingClosed => {
                "pairing closed after failed attempts: open it again on the phone"
            }
        })
    }
}

impl Refusal {
    fn code(self) -> u8 {
        match self {
            Refusal::NotPaired => 1,
            Refusal::Busy => 2,
            Refusal::PairingRejected => 3,
            Refusal::PairingClosed => 4,
        }
    }

    fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            1 => Refusal::NotPaired,
            2 => Refusal::Busy,
            3 => Refusal::PairingRejected,
            4 => Refusal::PairingClosed,
            _ => return None,
        })
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the system random number source failed");
    b
}

fn params() -> snow::params::NoiseParams {
    NOISE.parse().expect("valid protocol name")
}

/// A device's long-term key pair. Store it encrypted: Android Keystore on the
/// phone, DPAPI on the PC.
#[derive(Clone)]
pub struct Identity {
    private: [u8; 32],
    pub public: [u8; 32],
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({})", fingerprint(&self.public))
    }
}

impl Identity {
    pub fn generate() -> Self {
        let pair = Builder::new(params())
            .generate_keypair()
            .expect("key generation");
        let mut id = Identity {
            private: [0; 32],
            public: [0; 32],
        };
        id.private.copy_from_slice(&pair.private);
        id.public.copy_from_slice(&pair.public);
        id
    }

    /// Private key, then public key. Keep these bytes secret.
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut b = [0; 64];
        b[..32].copy_from_slice(&self.private);
        b[32..].copy_from_slice(&self.public);
        b
    }

    pub fn from_bytes(b: &[u8; 64]) -> Self {
        let (private, public) = b.split_at(32);
        Identity {
            private: private.try_into().expect("32 bytes"),
            public: public.try_into().expect("32 bytes"),
        }
    }
}

/// A short, readable form of a public key, for lists of saved devices.
pub fn fingerprint(key: &[u8; 32]) -> String {
    let h = Blake2s256::digest(key);
    h[..4]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join("-")
}

/// What each side says about itself inside the handshake, encrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Intro {
    pub version: u8,
    /// Shown to the other person, like "Liam's PC". At most [`MAX_NAME`] bytes.
    pub name: String,
    /// Chosen by the phone and stamped on every datagram. Zero from the PC.
    pub session: u32,
}

impl Intro {
    fn encode(&self) -> Vec<u8> {
        let mut name = self.name.as_bytes();
        while name.len() > MAX_NAME || std::str::from_utf8(name).is_err() {
            name = &name[..name.len() - 1];
        }
        let mut b = vec![self.version];
        b.extend_from_slice(&self.session.to_le_bytes());
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        b
    }

    fn decode(b: &[u8]) -> Result<Self> {
        let (&version, rest) = b.split_first().ok_or(Error::Malformed)?;
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let (session, rest) = rest.split_first_chunk::<4>().ok_or(Error::Malformed)?;
        let (&len, name) = rest.split_first().ok_or(Error::Malformed)?;
        if name.len() != len as usize || name.len() > MAX_NAME {
            return Err(Error::Malformed);
        }
        let name = std::str::from_utf8(name).map_err(|_| Error::Malformed)?;
        Ok(Intro {
            version,
            name: readable(name),
            session: u32::from_le_bytes(*session),
        })
    }
}

/// A name as it may be shown. Hidden and direction-changing characters could
/// make one device look like another on the pairing screen.
fn readable(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let clean: String = name.chars().filter(|c| !hidden(*c)).collect();
    match clean.trim() {
        "" => "Unnamed device".into(),
        n => n.into(),
    }
}

fn send_frame(w: &mut impl Write, data: &[u8]) -> Result<()> {
    if data.len() > MAX_FRAME {
        return Err(Error::Malformed);
    }
    w.write_all(&(data.len() as u16).to_le_bytes())?;
    w.write_all(data)?;
    w.flush()?;
    Ok(())
}

fn recv_frame<'b>(r: &mut impl Read, buf: &'b mut [u8; MAX_FRAME]) -> Result<&'b [u8]> {
    let mut len = [0; 2];
    r.read_exact(&mut len)?;
    let len = u16::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(Error::Malformed);
    }
    r.read_exact(&mut buf[..len])?;
    Ok(&buf[..len])
}

/// Runs the handshake as the PC, which starts it.
pub fn connect<S: Read + Write>(stream: &mut S, me: &Identity, intro: &Intro) -> Result<Session> {
    let mut hs = Builder::new(params())
        .local_private_key(&me.private)?
        .build_initiator()?;
    let (mut msg, mut buf, mut payload) = ([0; MAX_FRAME], [0; MAX_FRAME], [0; MAX_FRAME]);
    // -> e
    let n = hs.write_message(&[], &mut msg)?;
    send_frame(stream, &msg[..n])?;
    // <- e, ee, s, es, with the phone's intro
    let frame = recv_frame(stream, &mut buf)?;
    let n = hs.read_message(frame, &mut payload)?;
    let peer = Intro::decode(&payload[..n])?;
    // -> s, se, with ours
    let mine = Intro {
        session: 0,
        ..intro.clone()
    };
    let n = hs.write_message(&mine.encode(), &mut msg)?;
    send_frame(stream, &msg[..n])?;
    let session = peer.session;
    Session::finish(hs, peer, session)
}

/// Runs the handshake as the phone. `intro.session` becomes the session ID.
pub fn accept<S: Read + Write>(stream: &mut S, me: &Identity, intro: &Intro) -> Result<Session> {
    let mut hs = Builder::new(params())
        .local_private_key(&me.private)?
        .build_responder()?;
    let (mut msg, mut buf, mut payload) = ([0; MAX_FRAME], [0; MAX_FRAME], [0; MAX_FRAME]);
    let frame = recv_frame(stream, &mut buf)?;
    let n = hs.read_message(frame, &mut payload)?;
    if n != 0 {
        return Err(Error::Malformed);
    }
    let n = hs.write_message(&intro.encode(), &mut msg)?;
    send_frame(stream, &msg[..n])?;
    let frame = recv_frame(stream, &mut buf)?;
    let n = hs.read_message(frame, &mut payload)?;
    let peer = Intro::decode(&payload[..n])?;
    Session::finish(hs, peer, intro.session)
}

/// Encrypted messages over the TCP connection, after the handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// PC to phone, first: whether the PC has this phone saved.
    Hello {
        knows_you: bool,
    },
    /// Phone: both sides know each other, audio can start.
    Welcome,
    /// Phone: pairing is open and needed, run [`pair_as_pc`].
    PairBegin,
    /// Pairing steps.
    Commit([u8; 32]),
    Nonce([u8; 32]),
    Reveal([u8; 32]),
    /// The person on this side confirmed the code matches.
    Confirm,
    Refuse(Refusal),
}

impl Control {
    fn encode(&self) -> ([u8; 33], usize) {
        let mut b = [0; 33];
        let n = match *self {
            Control::Hello { knows_you } => {
                b[0] = 1;
                b[1] = knows_you as u8;
                2
            }
            Control::Welcome => {
                b[0] = 2;
                1
            }
            Control::PairBegin => {
                b[0] = 3;
                1
            }
            Control::Commit(x) | Control::Nonce(x) | Control::Reveal(x) => {
                b[0] = match self {
                    Control::Commit(_) => 4,
                    Control::Nonce(_) => 5,
                    _ => 6,
                };
                b[1..].copy_from_slice(&x);
                33
            }
            Control::Confirm => {
                b[0] = 7;
                1
            }
            Control::Refuse(r) => {
                b[0] = 8;
                b[1] = r.code();
                2
            }
        };
        (b, n)
    }

    fn decode(b: &[u8]) -> Result<Self> {
        let thirty_two = || -> Result<[u8; 32]> { b[1..].try_into().map_err(|_| Error::Malformed) };
        Ok(match (b.first(), b.len()) {
            (Some(1), 2) if b[1] <= 1 => Control::Hello {
                knows_you: b[1] == 1,
            },
            (Some(2), 1) => Control::Welcome,
            (Some(3), 1) => Control::PairBegin,
            (Some(4), 33) => Control::Commit(thirty_two()?),
            (Some(5), 33) => Control::Nonce(thirty_two()?),
            (Some(6), 33) => Control::Reveal(thirty_two()?),
            (Some(7), 1) => Control::Confirm,
            (Some(8), 2) => Control::Refuse(Refusal::from_code(b[1]).ok_or(Error::Malformed)?),
            _ => return Err(Error::Malformed),
        })
    }
}

/// Remembers recent counters so no packet is accepted twice.
struct Replay {
    newest: Option<u64>,
    /// Counter last accepted in each slot, indexed by counter modulo WINDOW.
    slots: Box<[u64; WINDOW]>,
}

impl Replay {
    fn new() -> Self {
        Replay {
            newest: None,
            slots: Box::new([u64::MAX; WINDOW]),
        }
    }

    fn fresh(&self, c: u64) -> bool {
        match self.newest {
            Some(n) if c.saturating_add(WINDOW as u64) <= n => false,
            _ => self.slots[c as usize % WINDOW] != c,
        }
    }

    fn mark(&mut self, c: u64) {
        self.slots[c as usize % WINDOW] = c;
        self.newest = Some(self.newest.map_or(c, |n| n.max(c)));
    }
}

/// An established, authenticated connection.
pub struct Session {
    transport: StatelessTransportState,
    pub peer_key: [u8; 32],
    pub peer: Intro,
    hash: [u8; 32],
    /// Stamped on every datagram of this connection.
    pub session: u32,
    sent: u64,
    control_sent: u64,
    control_seen: u64,
    replay: Replay,
}

impl Session {
    fn finish(hs: HandshakeState, peer: Intro, session: u32) -> Result<Self> {
        let hash: [u8; 32] = hs
            .get_handshake_hash()
            .try_into()
            .map_err(|_| Error::Handshake)?;
        let peer_key: [u8; 32] = hs
            .get_remote_static()
            .and_then(|k| k.try_into().ok())
            .ok_or(Error::Handshake)?;
        Ok(Session {
            transport: hs.into_stateless_transport_mode()?,
            peer_key,
            peer,
            hash,
            session,
            sent: 0,
            control_sent: CONTROL,
            control_seen: CONTROL,
            replay: Replay::new(),
        })
    }

    pub fn send_control(&mut self, w: &mut impl Write, c: Control) -> Result<()> {
        let (plain, n) = c.encode();
        let mut out = [0; 64];
        let len = self
            .transport
            .write_message(self.control_sent, &plain[..n], &mut out)?;
        self.control_sent += 1;
        send_frame(w, &out[..len])
    }

    /// Waits for the next control message. Anything tampered with is an error.
    pub fn recv_control(&mut self, r: &mut impl Read) -> Result<Control> {
        let mut buf = [0; MAX_FRAME];
        let frame = recv_frame(r, &mut buf)?;
        let mut out = [0; MAX_FRAME];
        let n = self
            .transport
            .read_message(self.control_seen, frame, &mut out)
            .map_err(|_| Error::Malformed)?;
        self.control_seen += 1;
        Control::decode(&out[..n])
    }

    /// Encrypts `inner` into a datagram and returns its length.
    pub fn seal(&mut self, inner: &[u8], out: &mut [u8; MAX_DATAGRAM]) -> Result<usize> {
        if inner.len() > MAX_INNER || self.sent >= CONTROL {
            return Err(Error::Malformed);
        }
        let counter = self.sent;
        self.sent += 1;
        let mut clear = [0; CLEAR];
        clear[0] = KIND_SEALED;
        clear[1..5].copy_from_slice(&self.session.to_le_bytes());
        clear[5..13].copy_from_slice(&counter.to_le_bytes());
        out[..CLEAR].copy_from_slice(&clear);
        let n = self.transport.write_message_with_additional_data(
            counter,
            &clear,
            inner,
            &mut out[CLEAR..],
        )?;
        Ok(CLEAR + n)
    }

    /// Checks and decrypts a datagram from the other side. Returns `None` for
    /// anything forged, damaged, replayed, too old or from another session.
    pub fn open<'b>(
        &mut self,
        datagram: &[u8],
        out: &'b mut [u8; MAX_DATAGRAM],
    ) -> Option<&'b [u8]> {
        if datagram.len() < OVERHEAD || datagram.len() > MAX_DATAGRAM {
            return None;
        }
        let (clear, body) = datagram.split_first_chunk::<CLEAR>()?;
        let session = u32::from_le_bytes(clear[1..5].try_into().ok()?);
        let counter = u64::from_le_bytes(clear[5..13].try_into().ok()?);
        if clear[0] != KIND_SEALED
            || session != self.session
            || counter >= CONTROL
            || !self.replay.fresh(counter)
        {
            return None;
        }
        let n = self
            .transport
            .read_message_with_additional_data(counter, clear, body, out)
            .ok()?;
        self.replay.mark(counter);
        Some(&out[..n])
    }
}

/// True if `datagram` claims to belong to `session`. A cheap filter before
/// [`Session::open`]; proves nothing by itself.
pub fn session_of(datagram: &[u8]) -> Option<u32> {
    let clear = datagram.first_chunk::<CLEAR>()?;
    (clear[0] == KIND_SEALED).then(|| u32::from_le_bytes([clear[1], clear[2], clear[3], clear[4]]))
}

fn commit(r: &[u8; 32]) -> [u8; 32] {
    let mut h = Blake2s256::new();
    h.update(b"phone-mic pairing commit v1");
    h.update(r);
    h.finalize().into()
}

/// The six digits. The handshake hash ties them to this exact connection, so
/// someone in the middle sees different digits on each side.
fn code(hash: &[u8; 32], pc: &[u8; 32], phone: &[u8; 32]) -> u32 {
    let mut h = Blake2s256::new();
    h.update(b"phone-mic pairing code v1");
    h.update(hash);
    h.update(pc);
    h.update(phone);
    let d = h.finalize();
    u32::from_le_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000
}

/// Pairing, PC side, after the phone sent `PairBegin`. Returns the code to show.
/// The PC commits to its number before it sees the phone's, so neither side
/// can steer the code.
pub fn pair_as_pc<S: Read + Write>(s: &mut Session, stream: &mut S) -> Result<u32> {
    let mine: [u8; 32] = random();
    s.send_control(stream, Control::Commit(commit(&mine)))?;
    let theirs = match s.recv_control(stream)? {
        Control::Nonce(n) => n,
        Control::Refuse(r) => return Err(Error::Refused(r)),
        _ => return Err(Error::Malformed),
    };
    s.send_control(stream, Control::Reveal(mine))?;
    Ok(code(&s.hash, &mine, &theirs))
}

/// Pairing, phone side, right after sending `PairBegin`. Returns the code to show.
pub fn pair_as_phone<S: Read + Write>(s: &mut Session, stream: &mut S) -> Result<u32> {
    let promised = match s.recv_control(stream)? {
        Control::Commit(c) => c,
        _ => return Err(Error::Malformed),
    };
    let mine: [u8; 32] = random();
    s.send_control(stream, Control::Nonce(mine))?;
    let theirs = match s.recv_control(stream)? {
        Control::Reveal(r) => r,
        _ => return Err(Error::Malformed),
    };
    if commit(&theirs) != promised {
        return Err(Error::Mismatch);
    }
    Ok(code(&s.hash, &theirs, &mine))
}

/// Formats a code the way both screens show it: "123 456".
pub fn show_code(code: u32) -> String {
    format!("{:03} {:03}", code / 1_000, code % 1_000)
}

/// Result of [`dial`].
pub struct Connected {
    pub session: Session,
    /// Keep this open: closing it tells the phone the PC left.
    pub tcp: std::net::TcpStream,
    /// True if the two were paired during this call: save `session.peer_key`.
    pub newly_paired: bool,
}

/// A connection with one deadline for everything read, so a device that sends
/// a byte now and then cannot hold it for minutes. Also gives up within a
/// tenth of a second once `stop` is set.
pub struct Deadline<'a> {
    tcp: &'a mut std::net::TcpStream,
    until: std::time::Instant,
    stop: &'a std::sync::atomic::AtomicBool,
}

impl<'a> Deadline<'a> {
    pub fn new(
        tcp: &'a mut std::net::TcpStream,
        within: std::time::Duration,
        stop: &'a std::sync::atomic::AtomicBool,
    ) -> Self {
        Self {
            tcp,
            until: std::time::Instant::now() + within,
            stop,
        }
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::ErrorKind;
        loop {
            if self.stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            let left = self
                .until
                .saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            let look = left.min(std::time::Duration::from_millis(100));
            self.tcp.set_read_timeout(Some(look))?;
            match self.tcp.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                r => return r,
            }
        }
    }
}

impl Write for Deadline<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tcp.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

/// Every step that needs no person must be done within this.
pub const STEP_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// The whole PC side of connecting: TCP, handshake, and pairing when either
/// side does not know the other. `knows` says whether a phone key is saved;
/// `confirm` shows the code and returns whether the person says it matches.
pub fn dial(
    to: std::net::SocketAddr,
    me: &Identity,
    name: &str,
    knows: impl Fn(&[u8; 32]) -> bool,
    confirm: impl FnMut(u32, &str) -> bool,
) -> Result<Connected> {
    static NEVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    dial_until(to, me, name, knows, confirm, &NEVER)
}

/// [`dial`], given up soon after `stop` is set.
pub fn dial_until(
    to: std::net::SocketAddr,
    me: &Identity,
    name: &str,
    knows: impl Fn(&[u8; 32]) -> bool,
    mut confirm: impl FnMut(u32, &str) -> bool,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Connected> {
    use std::time::Duration;
    let mut tcp = std::net::TcpStream::connect_timeout(&to, Duration::from_secs(3))?;
    tcp.set_nodelay(true)?;
    let intro = Intro {
        version: VERSION,
        name: name.into(),
        session: 0,
    };
    let mut soon = Deadline::new(&mut tcp, STEP_WITHIN, stop);
    let mut session = connect(&mut soon, me, &intro)?;
    let knows_you = knows(&session.peer_key);
    session.send_control(&mut soon, Control::Hello { knows_you })?;
    let mut newly_paired = false;
    loop {
        let mut soon = Deadline::new(&mut tcp, STEP_WITHIN, stop);
        match session.recv_control(&mut soon)? {
            // Our own list decides, never the other side's word.
            Control::Welcome if knows_you || newly_paired => break,
            Control::Welcome => return Err(Error::Stranger),
            Control::Refuse(r) => return Err(Error::Refused(r)),
            Control::PairBegin if !newly_paired => {
                let code = pair_as_pc(&mut session, &mut soon)?;
                if !confirm(code, &session.peer.name.clone()) {
                    session.send_control(&mut tcp, Control::Refuse(Refusal::PairingRejected))?;
                    return Err(Error::Refused(Refusal::PairingRejected));
                }
                session.send_control(&mut tcp, Control::Confirm)?;
                // The person at the phone may still be comparing the codes.
                let mut person = Deadline::new(&mut tcp, ANSWER_WITHIN + STEP_WITHIN * 2, stop);
                match session.recv_control(&mut person)? {
                    Control::Confirm => newly_paired = true,
                    Control::Refuse(r) => return Err(Error::Refused(r)),
                    _ => return Err(Error::Malformed),
                }
            }
            _ => return Err(Error::Malformed),
        }
    }
    tcp.set_read_timeout(None)?;
    Ok(Connected {
        session,
        tcp,
        newly_paired,
    })
}
