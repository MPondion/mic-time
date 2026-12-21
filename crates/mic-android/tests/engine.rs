//! Runs the phone engine on this PC with a fake microphone, real TCP and UDP,
//! and a PC that pairs, connects and listens the way the real one does.

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mic_android::engine::{Door, Microphone, PairView, Saved, Shared, Sink, run, serve};
use mic_codec::{Decoder, Quality};
use mic_core::packet::{AudioPacket, FrameLen};
use mic_core::playout::FrameDecoder;
use mic_link::{Connected, Error, Identity, MAX_DATAGRAM, Refusal, dial};
use mic_net::{Hello, PhoneState, Settings, Status};

/// Delivers a steady tone in uneven bursts, like a real phone.
#[derive(Clone, Default)]
struct FakeMic {
    opened: Arc<AtomicU32>,
    is_open: Arc<AtomicBool>,
    broken: Arc<AtomicBool>,
    unplug: Arc<AtomicBool>,
}

struct OpenMic(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Drop for OpenMic {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
        self.1.take().unwrap().join().unwrap();
    }
}

impl Microphone for FakeMic {
    type Open = OpenMic;

    fn open(&self, mut sink: Sink) -> Result<(OpenMic, String), String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err("broken".into());
        }
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.is_open.store(true, Ordering::SeqCst);
        let (is_open, unplug) = (self.is_open.clone(), self.unplug.clone());
        let thread = std::thread::spawn(move || {
            let (start, mut n) = (Instant::now(), 0usize);
            while is_open.load(Ordering::SeqCst) {
                let due = (start.elapsed().as_secs_f64() * 48_000.0) as usize;
                let audio: Vec<f32> = (n..due)
                    .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
                    .collect();
                n = due;
                sink.push(&audio);
                if unplug.swap(false, Ordering::SeqCst) {
                    sink.tap.failed.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        Ok((OpenMic(self.is_open.clone(), Some(thread)), "fake".into()))
    }
}

struct Phone {
    mic: FakeMic,
    shared: Arc<Shared>,
    door: Arc<Door>,
    threads: Vec<JoinHandle<()>>,
    tcp: SocketAddr,
    udp: SocketAddr,
}

/// A PC: its identity, its socket, and its connection once dialled.
struct Pc {
    id: Identity,
    socket: UdpSocket,
    link: Option<Connected>,
    to: SocketAddr,
}

const NORMAL: Settings = Settings {
    quality: Quality::Balanced,
    frame: FrameLen::Ms10,
    repeat: false,
};

impl Phone {
    /// A phone that already knows `paired`.
    fn start(paired: &[&Identity]) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (tcp, udp) = (listener.local_addr().unwrap(), socket.local_addr().unwrap());
        let known = paired
            .iter()
            .map(|p| Saved {
                key: p.public,
                name: "Saved PC".into(),
            })
            .collect();
        let door = Arc::new(Door::new(Identity::generate(), "Test phone", known));
        let (mic, shared) = (FakeMic::default(), Arc::new(Shared::default()));
        let (m, s, d) = (mic.clone(), shared.clone(), door.clone());
        let engine = std::thread::spawn(move || run(&socket, &m, &s, &d));
        let (s, d) = (shared.clone(), door.clone());
        let doorman = std::thread::spawn(move || serve(listener, d, s));
        Self {
            mic,
            shared,
            door,
            threads: vec![engine, doorman],
            tcp,
            udp,
        }
    }

    fn pc(&self, id: &Identity) -> Pc {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        Pc {
            id: id.clone(),
            socket,
            link: None,
            to: self.udp,
        }
    }

    /// Connects a PC the phone knows. Knows the phone too.
    fn connected(&self, id: &Identity) -> Pc {
        let mut pc = self.pc(id);
        pc.dial(self, |_, _| panic!("asked to pair")).unwrap();
        pc
    }

    /// Answers on the phone once a code appears; returns the code shown.
    fn answer_when_asked(&self, matches: bool) -> std::thread::JoinHandle<u32> {
        let door = self.door.clone();
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if let Some((code, _)) = door.pair_view().code {
                    door.answer(code, matches);
                    return code;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no code shown");
        })
    }
}

impl Pc {
    fn dial(
        &mut self,
        phone: &Phone,
        confirm: impl FnMut(u32, &str) -> bool,
    ) -> Result<bool, Error> {
        let known_phone = phone.door.fingerprint();
        let c = dial(
            phone.tcp,
            &self.id,
            "Test PC",
            |k| mic_link::fingerprint(k) == known_phone,
            confirm,
        )?;
        let fresh = c.newly_paired;
        self.link = Some(c);
        Ok(fresh)
    }

    /// Says hello once, then listens. Returns statuses and opened audio packets.
    fn talk(&mut self, settings: Settings, ms: u64) -> (Vec<Status>, Vec<Vec<u8>>) {
        let hello = Hello {
            settings,
            stamp: 77,
        };
        let mut wire = [0; MAX_DATAGRAM];
        let link = self.link.as_mut().unwrap();
        let n = link.session.seal(&hello.write(), &mut wire).unwrap();
        self.socket.send_to(&wire[..n], self.to).unwrap();
        self.listen(ms)
    }

    fn listen(&mut self, ms: u64) -> (Vec<Status>, Vec<Vec<u8>>) {
        let (mut statuses, mut audio) = (Vec::new(), Vec::new());
        let end = Instant::now() + Duration::from_millis(ms);
        let mut data = [0; MAX_DATAGRAM];
        let mut inner = [0; MAX_DATAGRAM];
        while Instant::now() < end {
            if let Ok(len) = self.socket.recv(&mut data) {
                let link = self.link.as_mut().unwrap();
                let opened = link
                    .session
                    .open(&data[..len], &mut inner)
                    .expect("unsealed packet");
                match Status::parse(opened) {
                    Some(s) => statuses.push(s),
                    None => audio.push(opened.to_vec()),
                }
            }
        }
        (statuses, audio)
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let ended = t.join();
            if !std::thread::panicking() {
                ended.unwrap();
            }
        }
        if !std::thread::panicking() {
            assert!(!self.mic.is_open.load(Ordering::SeqCst), "mic left open");
        }
    }
}

#[test]
fn the_microphone_stays_closed_until_a_paired_pc_connects() {
    let mine = Identity::generate();
    let phone = Phone::start(&[&mine]);
    // A stranger is refused, and an unsealed hello gets no answer at all.
    let mut stranger = phone.pc(&Identity::generate());
    let got = stranger.dial(&phone, |_, _| true);
    assert!(
        matches!(got, Err(Error::Refused(Refusal::NotPaired))),
        "{:?}",
        got.err()
    );
    let plain = Hello {
        settings: NORMAL,
        stamp: 1,
    };
    stranger.socket.send_to(&plain.write(), phone.udp).unwrap();
    let mut data = [0; MAX_DATAGRAM];
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        stranger.socket.recv(&mut data).is_err(),
        "stranger got an answer"
    );
    assert_eq!(phone.mic.opened.load(Ordering::SeqCst), 0);

    let mut pc = phone.connected(&mine);
    let (statuses, audio) = pc.talk(NORMAL, 500);
    assert_eq!(statuses[0].state, PhoneState::Live);
    assert_eq!(statuses[0].stamp, 77);
    assert!(audio.len() > 30, "{} packets", audio.len());
    assert_eq!(phone.shared.view.lock().unwrap().peer, "Test PC");
}

#[test]
fn audio_arrives_whole_at_every_setting() {
    let doubled = Settings {
        quality: Quality::High,
        frame: FrameLen::Ms5,
        repeat: true,
    };
    let raw = Settings {
        quality: Quality::Uncompressed,
        ..NORMAL
    };
    for s in [NORMAL, doubled, raw] {
        let mine = Identity::generate();
        let phone = Phone::start(&[&mine]);
        let (_, audio) = phone.connected(&mine).talk(s, 800);
        let mut decoder = Decoder::new().unwrap();
        let mut heard = vec![0f32; s.frame.samples()];
        let mut last = None;
        let mut peak = 0f32;
        for (i, data) in audio.iter().enumerate() {
            let p = AudioPacket::parse(data).unwrap();
            assert_eq!(p.frame, s.frame);
            assert_eq!(p.previous.is_some(), s.repeat && i > 0);
            if let Some(l) = last {
                assert_eq!(p.seq, l + 1);
            }
            last = Some(p.seq);
            assert!(decoder.decode(p.codec, p.audio, &mut heard));
            if i > 5 {
                peak = heard.iter().fold(peak, |m, v| m.max(v.abs()));
            }
        }
        assert!((0.45..0.56).contains(&peak), "{s:?}: peak {peak}");
        assert_eq!(phone.shared.dropped.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn mute_sends_silence_but_keeps_the_link() {
    let mine = Identity::generate();
    let phone = Phone::start(&[&mine]);
    let mut pc = phone.connected(&mine);
    pc.talk(NORMAL, 200);
    assert!(phone.shared.take_peak() > 0.4);
    phone.shared.muted.store(true, Ordering::Relaxed);
    let (statuses, _) = pc.talk(NORMAL, 200);
    assert!(statuses[0].muted);
    phone.shared.take_peak();
    let (_, audio) = pc.listen(200);
    assert!(audio.len() > 10);
    assert_eq!(phone.shared.take_peak(), 0.0);
}

#[test]
fn the_microphone_closes_when_the_pc_goes_away_and_reopens_later() {
    let mine = Identity::generate();
    let phone = Phone::start(&[&mine]);
    let mut pc = phone.connected(&mine);
    let (_, first) = pc.talk(NORMAL, 300);
    pc.listen(3_300);
    assert!(!phone.mic.is_open.load(Ordering::SeqCst));
    assert!(!phone.shared.view.lock().unwrap().live);
    std::thread::sleep(Duration::from_millis(1_000));
    let (_, again) = pc.talk(NORMAL, 300);
    let seq = |p: &Vec<u8>| AudioPacket::parse(p).unwrap().seq;
    let skipped = seq(&again[0]) - seq(&first[0]);
    // About 4.6 seconds passed, so about 460 frame numbers of 10 ms.
    assert!((440..520).contains(&skipped), "skipped {skipped}");
}

#[test]
fn a_microphone_that_fails_is_reported_and_retried() {
    let mine = Identity::generate();
    let phone = Phone::start(&[&mine]);
    let mut pc = phone.connected(&mine);
    phone.mic.broken.store(true, Ordering::SeqCst);
    let (statuses, _) = pc.talk(NORMAL, 200);
    assert_eq!(statuses[0].state, PhoneState::MicFailed);
    phone.mic.broken.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1_000));
    let (statuses, _) = pc.talk(NORMAL, 200);
    assert_eq!(statuses[0].state, PhoneState::Live);

    phone.mic.unplug.store(true, Ordering::SeqCst);
    pc.listen(200);
    assert!(!phone.mic.is_open.load(Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(1_000));
    let (statuses, audio) = pc.talk(NORMAL, 300);
    assert_eq!(statuses[0].state, PhoneState::Live);
    assert!(!audio.is_empty());
}

#[test]
fn pairing_saves_the_pc_and_is_not_needed_again() {
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let mut pc = phone.pc(&Identity::generate());
    let asked = phone.answer_when_asked(true);
    let mut shown_on_pc = 0;
    let fresh = pc
        .dial(&phone, |code, name| {
            assert_eq!(name, "Test phone");
            shown_on_pc = code;
            true
        })
        .unwrap();
    assert!(fresh);
    assert_eq!(asked.join().unwrap(), shown_on_pc, "codes differ");
    let saved = phone.door.known();
    assert_eq!((saved.len(), saved[0].name.as_str()), (1, "Test PC"));
    assert_eq!(saved[0].key, pc.id.public);
    // Pairing closes after one PC.
    assert!(!phone.door.pair_view().open);
    let (statuses, _) = pc.talk(NORMAL, 200);
    assert_eq!(statuses[0].state, PhoneState::Live);
}

#[test]
fn a_saved_pc_reconnects_without_pairing() {
    let mine = Identity::generate();
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let asked = phone.answer_when_asked(true);
    let mut pc = phone.pc(&mine);
    assert!(pc.dial(&phone, |_, _| true).unwrap());
    asked.join().unwrap();
    drop(pc);
    std::thread::sleep(Duration::from_millis(700));
    let mut pc = phone.pc(&mine);
    assert!(
        !pc.dial(&phone, |_, _| panic!("asked to pair again"))
            .unwrap()
    );
    assert_eq!(pc.talk(NORMAL, 200).0[0].state, PhoneState::Live);
}

#[test]
fn a_rejected_code_saves_nothing_and_three_rejections_close_pairing() {
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    for round in 0..3 {
        let asked = phone.answer_when_asked(false);
        let got = phone.pc(&Identity::generate()).dial(&phone, |_, _| true);
        asked.join().unwrap();
        let want = if round < 2 {
            Refusal::PairingRejected
        } else {
            Refusal::PairingClosed
        };
        assert!(
            matches!(got, Err(Error::Refused(r)) if r == want),
            "round {round}"
        );
    }
    assert!(phone.door.known().is_empty());
    assert!(!phone.door.pair_view().open);
    let got = phone.pc(&Identity::generate()).dial(&phone, |_, _| true);
    assert!(matches!(got, Err(Error::Refused(Refusal::NotPaired))));
    // The PC saying no is also a refusal.
    phone.door.open_pairing();
    let asked = phone.answer_when_asked(true);
    let got = phone.pc(&Identity::generate()).dial(&phone, |_, _| false);
    asked.join().unwrap();
    assert!(matches!(got, Err(Error::Refused(Refusal::PairingRejected))));
    assert!(phone.door.known().is_empty());
}

#[test]
fn a_second_pc_is_turned_away_but_the_same_pc_may_reconnect() {
    let (a, b) = (Identity::generate(), Identity::generate());
    let phone = Phone::start(&[&a, &b]);
    let mut first = phone.connected(&a);
    assert_eq!(first.talk(NORMAL, 200).0[0].state, PhoneState::Live);
    let got = phone.pc(&b).dial(&phone, |_, _| true);
    assert!(matches!(got, Err(Error::Refused(Refusal::Busy))));
    // A after a network change: the new connection replaces the old one.
    let mut again = phone.connected(&a);
    let (statuses, audio) = again.talk(NORMAL, 300);
    assert_eq!(statuses[0].state, PhoneState::Live);
    assert!(audio.len() > 10);
    // The old session's packets are now ignored.
    let (old, _) = first.talk(NORMAL, 200);
    assert!(old.is_empty());
}

#[test]
fn closing_the_connection_or_forgetting_the_pc_stops_the_audio() {
    let mine = Identity::generate();
    let phone = Phone::start(&[&mine]);
    let mut pc = phone.connected(&mine);
    pc.talk(NORMAL, 200);
    assert!(phone.mic.is_open.load(Ordering::SeqCst));
    drop(pc.link.take().unwrap().tcp);
    std::thread::sleep(Duration::from_millis(1_000));
    assert!(
        !phone.mic.is_open.load(Ordering::SeqCst),
        "mic still open after the PC left"
    );

    let mut pc = phone.connected(&mine);
    pc.talk(NORMAL, 200);
    assert!(phone.mic.is_open.load(Ordering::SeqCst));
    phone.door.forget(&mine.public);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !phone.mic.is_open.load(Ordering::SeqCst),
        "forgotten PC still heard"
    );
    let got = phone.pc(&mine).dial(&phone, |_, _| true);
    assert!(matches!(got, Err(Error::Refused(Refusal::NotPaired))));
}

#[test]
fn one_yes_pairs_only_one_pc_even_when_two_ask_at_once() {
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let dial_in_background = |phone: &Phone| {
        let (tcp, fp, id) = (phone.tcp, phone.door.fingerprint(), Identity::generate());
        std::thread::spawn(move || {
            let r = dial(
                tcp,
                &id,
                "Test PC",
                |k| mic_link::fingerprint(k) == fp,
                |_, _| true,
            );
            (r.is_ok(), Instant::now())
        })
    };
    let first = dial_in_background(&phone);
    // Let the first reach the code screen, then a second PC asks too.
    let end = Instant::now() + Duration::from_secs(5);
    while phone.door.pair_view().code.is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let second = dial_in_background(&phone);
    // A second PC is told the phone is busy at once, not left waiting.
    let (second_paired, second_done) = second.join().unwrap();
    assert!(!second_paired);
    assert!(
        phone.door.pair_view().code.is_some(),
        "the first PC's code stays on screen"
    );
    // The person says yes once, to the code on screen.
    phone
        .door
        .answer(phone.door.pair_view().code.unwrap().0, true);
    let (first_paired, _) = first.join().unwrap();
    assert!(first_paired);
    assert_eq!(phone.door.known().len(), 1);
    assert!(second_done.elapsed() < Duration::from_secs(10));
}

#[test]
fn after_it_matches_the_phone_shows_it_is_waiting_for_the_pc() {
    let phone = Phone::start(&[]);
    phone.shared.view.lock().unwrap().error = "an earlier refusal".into();
    phone.door.open_pairing();
    let door = phone.door.clone();
    let shared = phone.shared.clone();
    // The PC's person takes their time: they answer only once the phone
    // person has said yes, and note what the phone showed meanwhile.
    let seen = Arc::new(Mutex::new(None));
    let saw = seen.clone();
    let pc = {
        let (tcp, fp, id) = (phone.tcp, phone.door.fingerprint(), Identity::generate());
        std::thread::spawn(move || {
            dial(
                tcp,
                &id,
                "Test PC",
                |k| mic_link::fingerprint(k) == fp,
                |_, _| {
                    let end = Instant::now() + Duration::from_secs(5);
                    while !door.pair_view().waiting_for_pc && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let v = door.pair_view();
                    *saw.lock().unwrap() = Some((
                        v.waiting_for_pc,
                        v.code.is_some(),
                        shared.view.lock().unwrap().error.clone(),
                    ));
                    true
                },
            )
            .is_ok()
        })
    };
    let end = Instant::now() + Duration::from_secs(5);
    while phone.door.pair_view().code.is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !phone.door.pair_view().waiting_for_pc,
        "not before the person answers"
    );
    phone
        .door
        .answer(phone.door.pair_view().code.unwrap().0, true);
    assert!(pc.join().unwrap());
    let (waiting, code_shown, error) = seen.lock().unwrap().clone().unwrap();
    assert!(
        waiting && code_shown,
        "the phone said it was waiting for the PC"
    );
    assert_eq!(error, "", "the old refusal was cleared when pairing began");
    assert_eq!(phone.door.pair_view(), PairView::default());
}

#[test]
fn a_paired_pc_connects_straight_after_a_flood_of_silent_connections() {
    let pc_id = Identity::generate();
    let phone = Phone::start(&[&pc_id]);
    // Connections that never say anything, as someone on the Wi-Fi could open.
    let flood: Vec<_> = (0..200)
        .filter_map(|_| std::net::TcpStream::connect(phone.tcp).ok())
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    // The phone turns away what it cannot hold, and keeps going.
    assert!(!phone.shared.stop.load(std::sync::atomic::Ordering::Relaxed));
    drop(flood);
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    let mut pc = phone.connected(&pc_id);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
    // Long enough for an answer on a PC busy with other tests.
    let (statuses, _) = pc.talk(NORMAL, 1000);
    assert_eq!(statuses[0].state, PhoneState::Live);
}

/// One byte every so often must not hold a place at the door for minutes.
#[test]
fn a_stranger_who_dribbles_bytes_is_cut_off() {
    use std::io::Write;
    let phone = Phone::start(&[]);
    let mut tcp = std::net::TcpStream::connect(phone.tcp).unwrap();
    let began = Instant::now();
    let cut_off = loop {
        // Never a complete message: the length says 1,000 bytes.
        if tcp.write_all(&[0xE8]).is_err() {
            break true;
        }
        if began.elapsed() > Duration::from_secs(9) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    assert!(cut_off, "still connected after 9 s");
}

/// A PC that lost power never closes its connection.
#[test]
fn a_pc_that_vanished_does_not_lock_out_another() {
    let (a, b) = (Identity::generate(), Identity::generate());
    let phone = Phone::start(&[&a, &b]);
    let mut gone = phone.connected(&a);
    gone.talk(NORMAL, 200);
    // The connection stays open, but no more hellos come.
    std::thread::sleep(Duration::from_millis(3_500));
    let mut next = phone.connected(&b);
    let (statuses, _) = next.talk(NORMAL, 200);
    assert_eq!(statuses[0].state, PhoneState::Live);
}

/// The slow drip again, but after the handshake, while pairing is open.
#[test]
fn a_stranger_cannot_hold_up_pairing() {
    use std::io::Write;
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let mut tcp = std::net::TcpStream::connect(phone.tcp).unwrap();
    let intro = mic_link::Intro {
        version: mic_link::VERSION,
        name: "Stranger".into(),
        session: 0,
    };
    let mut s = mic_link::connect(&mut tcp, &Identity::generate(), &intro).unwrap();
    let hello = mic_link::Control::Hello { knows_you: false };
    s.send_control(&mut tcp, hello).unwrap();
    assert_eq!(
        s.recv_control(&mut tcp).unwrap(),
        mic_link::Control::PairBegin
    );
    tcp.write_all(&1_000u16.to_le_bytes()).unwrap();
    let drip = std::thread::spawn(move || {
        for _ in 0..16 {
            let _ = tcp.write_all(&[7]);
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    std::thread::sleep(Duration::from_millis(6_500));
    let answer = phone.answer_when_asked(true);
    let paired = phone.pc(&Identity::generate()).dial(&phone, |_, _| true);
    assert!(
        paired.is_ok_and(|fresh| fresh),
        "an honest PC could not pair"
    );
    answer.join().unwrap();
    drip.join().unwrap();
}

/// A yes given while the screen was still changing to another PC's code.
#[test]
fn a_yes_counts_only_for_the_code_it_was_given_for() {
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let (door, id) = (phone.door.clone(), Identity::generate());
    let asked = std::thread::spawn(move || {
        while door.pair_view().code.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (code, _) = door.pair_view().code.unwrap();
        door.answer((code + 1) % 1_000_000, true);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!door.pair_view().waiting_for_pc);
        door.answer(code, false);
    });
    assert!(phone.pc(&id).dial(&phone, |_, _| true).is_err());
    asked.join().unwrap();
    assert!(phone.door.known().is_empty());
}

/// The PC's yes may still be unread when the person at the phone says no.
/// Hanging up on it would lose the refusal on the way.
#[test]
fn a_no_reaches_a_pc_that_had_already_said_yes() {
    let phone = Phone::start(&[]);
    phone.door.open_pairing();
    let mut tcp = std::net::TcpStream::connect(phone.tcp).unwrap();
    let intro = mic_link::Intro {
        version: mic_link::VERSION,
        name: "Test PC".into(),
        session: 0,
    };
    let mut s = mic_link::connect(&mut tcp, &Identity::generate(), &intro).unwrap();
    s.send_control(&mut tcp, mic_link::Control::Hello { knows_you: false })
        .unwrap();
    assert!(matches!(
        s.recv_control(&mut tcp).unwrap(),
        mic_link::Control::PairBegin
    ));
    let code = mic_link::pair_as_pc(&mut s, &mut tcp).unwrap();
    s.send_control(&mut tcp, mic_link::Control::Confirm)
        .unwrap();
    while phone.door.pair_view().code.is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    phone.door.answer(code, false);
    std::thread::sleep(Duration::from_millis(400));
    let got = s.recv_control(&mut tcp);
    assert!(
        matches!(got, Ok(mic_link::Control::Refuse(Refusal::PairingRejected))),
        "{:?}",
        got.err()
    );
}
