//! The supervisor against the real phone engine, run in this process with a
//! fake microphone, over real TCP and UDP on 127.0.0.1.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mic_android::engine::{Door, Microphone, Saved, Shared, Sink, run, serve};
use mic_codec::Quality;
use mic_core::packet::FrameLen;
use mic_core::playout::DelayPreset;
use mic_link::Identity;
use mic_pc::discover::Nearby;
use mic_pc::pc::{Candidate, Config, Pc, Snapshot, State, Target};
use mic_pc::receiver::{Output, ReceiverConfig, Speakers};
use mic_pc::{Result, store};

/// The key store is one folder per process, so tests take turns.
fn setup() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    static HOME: OnceLock<()> = OnceLock::new();
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    HOME.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("mic-pc-supervisor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: set once, while every other test waits on SERIAL.
        unsafe { std::env::set_var("MIC_HOME", &dir) };
    });
    turn
}

/// A steady tone, delivered every few milliseconds.
#[derive(Clone, Default)]
struct FakeMic;

struct OpenMic(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Drop for OpenMic {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
        self.1.take().unwrap().join().unwrap();
    }
}

impl Microphone for FakeMic {
    type Open = OpenMic;

    fn open(&self, mut sink: Sink) -> std::result::Result<(OpenMic, String), String> {
        let open = Arc::new(AtomicBool::new(true));
        let is_open = open.clone();
        let thread = std::thread::spawn(move || {
            let (start, mut n) = (Instant::now(), 0usize);
            while is_open.load(Ordering::SeqCst) {
                let due = (start.elapsed().as_secs_f64() * 48_000.0) as usize;
                let audio: Vec<f32> = (n..due)
                    .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
                    .collect();
                n = due;
                sink.push(&audio);
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        Ok((OpenMic(open, Some(thread)), "fake".into()))
    }
}

/// TCP and UDP on one port number. With port 0 the system picks a free TCP port, but Windows
/// may reserve the same number for UDP (error 10013), so pick again until both bind.
fn bind_pair(port: u16) -> (TcpListener, UdpSocket) {
    for _ in 0..50 {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let picked = listener.local_addr().unwrap().port();
        match UdpSocket::bind(("127.0.0.1", picked)) {
            Ok(socket) => return (listener, socket),
            Err(e) if port == 0 => drop((listener, e)),
            // Another test may be borrowing it for a moment.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                drop(listener);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => panic!("UDP port {picked}: {e}"),
        }
    }
    panic!("no port free for both TCP and UDP");
}

/// The phone engine on one port number for TCP and UDP, as the app uses.
struct Phone {
    id: [u8; 64],
    shared: Arc<Shared>,
    door: Arc<Door>,
    threads: Vec<JoinHandle<()>>,
    port: u16,
}

/// The person at the phone taps an answer, if a code is still shown.
fn answer(phone: &Phone, matches: bool) {
    if let Some((code, _)) = phone.door.pair_view().code {
        phone.door.answer(code, matches);
    }
}

impl Phone {
    fn start(id: &Identity, knows_pc: bool, port: u16) -> Self {
        let (listener, socket) = bind_pair(port);
        let port = listener.local_addr().unwrap().port();
        let known = if knows_pc {
            vec![Saved {
                key: store::identity().unwrap().public,
                name: "Test PC".into(),
            }]
        } else {
            vec![]
        };
        let bytes = id.to_bytes();
        let door = Arc::new(Door::new(Identity::from_bytes(&bytes), "Test phone", known));
        let shared = Arc::new(Shared::default());
        let (s, d) = (shared.clone(), door.clone());
        let engine = std::thread::spawn(move || run(&socket, &FakeMic, &s, &d));
        let (s, d) = (shared.clone(), door.clone());
        let doorman = std::thread::spawn(move || serve(listener, d, s));
        Self {
            id: bytes,
            shared,
            door,
            threads: vec![engine, doorman],
            port,
        }
    }

    fn public(&self) -> [u8; 32] {
        Identity::from_bytes(&self.id).public
    }

    fn at(&self) -> Target {
        let a = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.port);
        Target::Address { tcp: a, udp: a }
    }

    fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            t.join().unwrap();
        }
    }
}

fn config(target: Target) -> Config {
    Config {
        name: "Test PC".into(),
        target,
        may_pair: true,
        keep_trying: false,
        receiver: ReceiverConfig {
            output: Output::Null { period_us: 10_000 },
            speakers: Speakers::Off,
            small_buffers: true,
            allow_any_output: false,
            delay: DelayPreset::Normal,
            effects: mic_dsp::Preset::Raw.settings(),
        },
        settings: mic_net::Settings {
            quality: Quality::Balanced,
            frame: FrameLen::Ms10,
            repeat: false,
        },
        answer_within: Duration::from_secs(5),
        search_every: Duration::from_millis(200),
        search: mic_pc::discover::search,
    }
}

/// Polls until `done`, keeping every state seen. Panics with them on timeout.
fn wait_for(
    pc: &Pc,
    within: Duration,
    seen: &mut Vec<State>,
    done: impl Fn(&Snapshot) -> bool,
) -> Snapshot {
    let until = Instant::now() + within;
    loop {
        let s = pc.snapshot();
        if seen.last() != Some(&s.state) {
            seen.push(s.state.clone());
        }
        if done(&s) {
            return s;
        }
        assert!(Instant::now() < until, "timed out; states seen: {seen:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn paired_phone(port: u16) -> Phone {
    let phone = Phone::start(&Identity::generate(), true, port);
    store::save(phone.public(), "Test phone").unwrap();
    phone
}

#[test]
fn a_paired_phone_goes_live() {
    let _turn = setup();
    let phone = paired_phone(0);
    let pc = Pc::start(config(phone.at())).unwrap();
    let mut seen = vec![];
    let s = wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Live && s.stats.received > 0
    });
    assert_eq!(s.phone.as_deref(), Some("Test phone"));
    assert_eq!(s.reconnects, 0);
    let started = pc.started().expect("the receiver says what it opened");
    assert_eq!(started.output_name, "no output");
    assert_eq!(started.echo_from, None);
    let s = wait_for(&pc, Duration::from_secs(2), &mut seen, |s| {
        s.trip_us.is_some()
    });
    assert!(s.delay_estimate_us.unwrap() > 0);
    assert!(pc.report().is_some_and(|r| r.contains("received")));
    assert!(!seen.iter().any(|s| matches!(s, State::Pairing { .. })));
    pc.stop();
    phone.stop();
}

#[test]
fn pairing_waits_for_an_answer_and_saves_the_phone() {
    let _turn = setup();
    let phone = Phone::start(&Identity::generate(), false, 0);
    phone.door.open_pairing();
    let pc = Pc::start(config(phone.at())).unwrap();
    let mut seen = vec![];
    let s = wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        matches!(s.state, State::Pairing { .. })
    });
    let State::Pairing { phone: name, code } = s.state else {
        unreachable!()
    };
    assert_eq!(name, "Test phone");
    let (shown, asking) = phone.door.pair_view().code.expect("the phone shows a code");
    assert_eq!(code, mic_link::show_code(shown));
    assert_eq!(asking, "Test PC");
    // Still waiting: nothing happens without an answer.
    std::thread::sleep(Duration::from_millis(300));
    assert!(matches!(pc.snapshot().state, State::Pairing { .. }));

    pc.answer_pairing(true);
    answer(&phone, true);
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Live
    });
    assert!(
        store::phones()
            .unwrap()
            .iter()
            .any(|p| p.key == phone.public())
    );
    pc.stop();
    phone.stop();
}

#[test]
fn an_unanswered_pairing_expires() {
    let _turn = setup();
    let phone = Phone::start(&Identity::generate(), false, 0);
    phone.door.open_pairing();
    let mut cfg = config(phone.at());
    cfg.answer_within = Duration::from_millis(300);
    let pc = Pc::start(cfg).unwrap();
    let mut seen = vec![];
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        matches!(s.state, State::Pairing { .. })
    });
    let s = wait_for(&pc, Duration::from_secs(1), &mut seen, |s| {
        !matches!(s.state, State::Pairing { .. })
    });
    assert!(matches!(s.state, State::Failed(_)), "{:?}", s.state);
    assert!(
        !store::phones()
            .unwrap()
            .iter()
            .any(|p| p.key == phone.public())
    );
    pc.stop();
    phone.stop();
}

#[test]
fn a_restarted_phone_is_called_again_without_pairing() {
    let _turn = setup();
    let phone = paired_phone(0);
    let (id, port) = (Identity::from_bytes(&phone.id), phone.port);
    let pc = Pc::start(config(phone.at())).unwrap();
    let mut seen = vec![];
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Live
    });
    phone.stop();
    wait_for(&pc, Duration::from_secs(6), &mut seen, |s| {
        s.state == State::Lost
    });

    let phone = Phone::start(&id, true, port);
    let before = pc.snapshot().stats.received;
    wait_for(&pc, Duration::from_secs(10), &mut seen, |s| {
        s.state == State::Live && s.stats.received > before + 50
    });
    assert!(
        !seen.iter().any(|s| matches!(s, State::Pairing { .. })),
        "{seen:?}"
    );
    assert_eq!(pc.snapshot().reconnects, 1);
    pc.stop();
    phone.stop();
}

#[test]
fn a_phone_that_forgot_this_pc_stops_with_the_reason() {
    let _turn = setup();
    let phone = paired_phone(0);
    let pc = Pc::start(config(phone.at())).unwrap();
    let mut seen = vec![];
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Live
    });
    // Forgotten, and open to pairing: a reconnect must still not pair.
    phone.door.forget(&store::identity().unwrap().public);
    phone.door.open_pairing();
    let s = wait_for(&pc, Duration::from_secs(10), &mut seen, |s| {
        matches!(s.state, State::Failed(_))
    });
    let State::Failed(why) = s.state else {
        unreachable!()
    };
    assert!(why.contains("no longer recognises"), "{why}");
    assert!(
        !seen.iter().any(|s| matches!(s, State::Pairing { .. })),
        "{seen:?}"
    );
    pc.stop();
    phone.stop();
}

static FOUND: Mutex<Vec<Nearby>> = Mutex::new(Vec::new());

fn fake_search(_wait: Duration) -> Result<Vec<Nearby>> {
    Ok(FOUND.lock().unwrap().clone())
}

fn announce(phone: &Phone) {
    *FOUND.lock().unwrap() = vec![Nearby {
        name: "Test phone".into(),
        addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: phone.port,
        fingerprint: mic_link::fingerprint(&phone.public()),
        paired: true,
    }];
}

#[test]
fn a_moved_phone_is_followed() {
    let _turn = setup();
    let phone = paired_phone(0);
    let id = Identity::from_bytes(&phone.id);
    announce(&phone);
    let mut cfg = config(Target::Find);
    cfg.search = fake_search;
    let pc = Pc::start(cfg).unwrap();
    let mut seen = vec![];
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Live
    });

    // The phone comes back somewhere else.
    phone.stop();
    let moved = Phone::start(&id, true, 0);
    announce(&moved);
    let before = pc.snapshot().stats.received;
    wait_for(&pc, Duration::from_secs(10), &mut seen, |s| {
        s.state == State::Live && s.stats.received > before + 50
    });
    assert!(moved.shared.sent.load(Ordering::Relaxed) > 0);
    pc.stop();
    moved.stop();
}

#[test]
fn several_paired_phones_are_named_not_picked() {
    let _turn = setup();
    let mut two = vec![];
    for name in ["Galaxy", "Tablet"] {
        two.push(Nearby {
            name: name.into(),
            addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 1,
            fingerprint: name.into(),
            paired: true,
        });
    }
    *FOUND.lock().unwrap() = two;
    let mut cfg = config(Target::Find);
    cfg.search = fake_search;
    let pc = Pc::start(cfg).unwrap();
    let mut seen = vec![];
    let s = wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        matches!(s.state, State::Several(_))
    });
    let named = |n: &str| Candidate {
        name: n.into(),
        fingerprint: n.into(),
    };
    assert_eq!(
        s.state,
        State::Several(vec![named("Galaxy"), named("Tablet")])
    );
    // Picking one calls it: here nothing listens, which ends the attempt.
    pc.pick_phone("Tablet");
    wait_for(&pc, Duration::from_secs(5), &mut seen, |s| {
        matches!(s.state, State::Failed(_))
    });
    pc.stop();
}

/// As the tray app calls: only a phone it knows, for as long as it takes.
fn patient(target: Target) -> Config {
    Config {
        may_pair: false,
        keep_trying: true,
        ..config(target)
    }
}

#[test]
fn a_tray_app_keeps_trying_until_the_phone_answers() {
    let _turn = setup();
    let id = Identity::generate();
    store::save(id.public, "Test phone").unwrap();
    // A port nothing listens on.
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = free.local_addr().unwrap();
    drop(free);
    let pc = Pc::start(patient(Target::Address { tcp: a, udp: a })).unwrap();
    let mut seen = vec![];
    let s = wait_for(&pc, Duration::from_secs(10), &mut seen, |s| {
        matches!(s.state, State::Retrying(_))
    });
    assert_eq!(s.state, State::Retrying("cannot reach the phone".into()));
    let phone = Phone::start(&id, true, a.port());
    wait_for(&pc, Duration::from_secs(15), &mut seen, |s| {
        s.state == State::Live
    });
    pc.stop();
    phone.stop();
}

#[test]
fn a_phone_that_forgot_this_pc_is_not_called_in_a_loop() {
    let _turn = setup();
    let phone = Phone::start(&Identity::generate(), false, 0);
    store::save(phone.public(), "Test phone").unwrap();
    phone.door.open_pairing();
    let pc = Pc::start(patient(phone.at())).unwrap();
    let mut seen = vec![];
    wait_for(&pc, Duration::from_secs(3), &mut seen, |s| {
        s.state == State::Forgotten
    });
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(pc.snapshot().state, State::Forgotten);
    assert!(
        !seen.iter().any(|s| matches!(s, State::Pairing { .. })),
        "{seen:?}"
    );
    pc.stop();
    phone.stop();
}

#[test]
fn pairing_started_on_the_pc_first_waits_for_the_phone() {
    let _turn = setup();
    let phone = Phone::start(&Identity::generate(), false, 0);
    let pc = Pc::start(Config {
        may_pair: true,
        ..patient(phone.at())
    })
    .unwrap();
    let mut seen = vec![];
    let s = wait_for(&pc, Duration::from_secs(5), &mut seen, |s| {
        matches!(s.state, State::Retrying(_) | State::Failed(_))
    });
    let State::Retrying(why) = s.state else {
        panic!("gave up: {seen:?}")
    };
    assert!(why.contains("Pair a PC"), "{why}");
    // Nothing is paired until the phone's own button is pressed.
    phone.door.open_pairing();
    wait_for(&pc, Duration::from_secs(5), &mut seen, |s| {
        matches!(s.state, State::Pairing { .. })
    });
    pc.stop();
    phone.stop();
}

/// Someone on the same Wi-Fi copies the paired phone's public announcement.
/// The PC must neither play them nor give up on the real phone.
#[test]
fn an_impostor_is_not_played_and_does_not_stop_the_search() {
    static AT: Mutex<Option<Nearby>> = Mutex::new(None);
    let _turn = setup();
    let real = paired_phone(0);
    let nearby = |port| Nearby {
        name: "Test phone".into(),
        addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
        fingerprint: mic_link::fingerprint(&real.public()),
        paired: true,
    };
    for refuses in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        *AT.lock().unwrap() = Some(nearby(listener.local_addr().unwrap().port()));
        let impostor = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let intro = mic_link::Intro {
                version: mic_link::VERSION,
                name: "Test phone".into(),
                session: 5,
            };
            let mut s = mic_link::accept(&mut tcp, &Identity::generate(), &intro).unwrap();
            let _ = s.recv_control(&mut tcp);
            let say = if refuses {
                mic_link::Control::Refuse(mic_link::Refusal::NotPaired)
            } else {
                mic_link::Control::Welcome
            };
            let _ = s.send_control(&mut tcp, say);
            std::thread::sleep(Duration::from_millis(300));
        });
        let pc = Pc::start(Config {
            may_pair: false,
            keep_trying: true,
            search: |_| Ok(AT.lock().unwrap().iter().cloned().collect()),
            ..config(Target::Find)
        })
        .unwrap();
        impostor.join().unwrap();
        assert_eq!(pc.snapshot().phone, None, "refuses: {refuses}");
        // The impostor leaves; the real phone is found without any help.
        *AT.lock().unwrap() = Some(nearby(real.port));
        let mut seen = vec![];
        wait_for(&pc, Duration::from_secs(10), &mut seen, |s| {
            s.state == State::Live
        });
        pc.stop();
    }
    real.stop();
}

/// Accepts connections and never says a word.
fn silent() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

#[test]
fn hanging_up_does_not_wait_for_a_silent_phone() {
    let _turn = setup();
    let (_quiet, port) = silent();
    let a = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let pc = Pc::start(patient(Target::Address { tcp: a, udp: a })).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    pc.stop();
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn a_garbled_answer_does_not_stop_the_calling() {
    let _turn = setup();
    let id = Identity::generate();
    store::save(id.public, "Test phone").unwrap();
    let (listener, port) = silent();
    let a = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let pc = Pc::start(patient(Target::Address { tcp: a, udp: a })).unwrap();
    {
        use std::io::Write;
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.write_all(&[20, 0]).unwrap();
        tcp.write_all(&[9; 20]).unwrap();
        std::thread::sleep(Duration::from_millis(300));
    }
    drop(listener);
    let phone = Phone::start(&id, true, port);
    wait_for(&pc, Duration::from_secs(10), &mut vec![], |s| {
        s.state == State::Live
    });
    pc.stop();
    phone.stop();
}

/// Copies of the phone's announcement, listed before the real one.
#[test]
fn copied_announcements_do_not_hide_the_phone() {
    let _turn = setup();
    let phone = paired_phone(0);
    announce(&phone);
    {
        let mut found = FOUND.lock().unwrap();
        let mut fake = found[0].clone();
        // Nothing listens there.
        fake.port = 9;
        found.insert(0, fake.clone());
        found.insert(0, fake);
    }
    let mut cfg = patient(Target::Find);
    cfg.search = fake_search;
    let pc = Pc::start(cfg).unwrap();
    wait_for(&pc, Duration::from_secs(12), &mut vec![], |s| {
        s.state == State::Live
    });
    pc.stop();
    phone.stop();
}
