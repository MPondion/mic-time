//! The controller against the real phone engine, run in this process with a
//! fake microphone. No window, no sound card.

use std::net::{IpAddr, Ipv4Addr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mic_android::engine::{Door, Microphone, Saved, Shared, Sink, run, serve};
use mic_desktop::controller::{Controller, Options};
use mic_desktop::view::{Screen, View};
use mic_link::Identity;
use mic_pc::discover::Nearby;
use mic_pc::{effects, store};
use mic_win::DeviceInfo;

static FOUND: Mutex<Vec<Nearby>> = Mutex::new(Vec::new());
static DEVICES: Mutex<Vec<DeviceInfo>> = Mutex::new(Vec::new());

/// The key store is one folder per process, so tests take turns, each with
/// an empty folder and one cable plus speakers installed.
fn setup() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("mic-desktop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: always the same value, set while every other test waits.
    unsafe { std::env::set_var("MIC_HOME", &dir) };
    FOUND.lock().unwrap().clear();
    *DEVICES.lock().unwrap() = vec![
        device("speakers", "Speakers (Realtek)", false),
        device("cable", "CABLE Input (VB-Audio Virtual Cable)", true),
    ];
    turn
}

fn device(id: &str, name: &str, is_virtual: bool) -> DeviceInfo {
    DeviceInfo {
        id: id.into(),
        name: name.into(),
        is_virtual,
    }
}

fn controller() -> Controller {
    Controller::new(Options {
        pc_name: "Test PC".into(),
        search: |_| {
            // The real search takes a while too.
            std::thread::sleep(Duration::from_millis(50));
            Ok(FOUND.lock().unwrap().clone())
        },
        outputs: || Ok(DEVICES.lock().unwrap().clone()),
        null_output: true,
    })
}

/// A steady tone, delivered every few milliseconds.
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

    fn open(&self, mut sink: Sink) -> Result<(OpenMic, String), String> {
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

/// The phone engine on one port number for TCP and UDP, as the app uses.
struct Phone {
    key: [u8; 32],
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
    fn start(knows_pc: bool) -> Self {
        let id = Identity::generate();
        let key = id.public;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let socket = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        let known = if knows_pc {
            vec![Saved {
                key: store::identity().unwrap().public,
                name: "Test PC".into(),
            }]
        } else {
            vec![]
        };
        let door = Arc::new(Door::new(id, "Test phone", known));
        let shared = Arc::new(Shared::default());
        let (s, d) = (shared.clone(), door.clone());
        let engine = std::thread::spawn(move || run(&socket, &FakeMic, &s, &d));
        let (s, d) = (shared.clone(), door.clone());
        let doorman = std::thread::spawn(move || serve(listener, d, s));
        Self {
            key,
            shared,
            door,
            threads: vec![engine, doorman],
            port,
        }
    }

    fn announce(&self, paired: bool) {
        *FOUND.lock().unwrap() = vec![Nearby {
            name: "Test phone".into(),
            addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: self.port,
            fingerprint: mic_link::fingerprint(&self.key),
            paired,
        }];
    }

    fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            t.join().unwrap();
        }
    }
}

/// A phone this PC knows, found on the network.
fn paired_phone() -> Phone {
    let phone = Phone::start(true);
    store::save(phone.key, "Test phone").unwrap();
    phone.announce(true);
    phone
}

/// A stranger that has pairing open.
fn new_phone() -> Phone {
    let phone = Phone::start(false);
    phone.door.open_pairing();
    phone.announce(false);
    phone
}

fn wait_for(c: &Controller, what: &str, done: impl Fn(&View, f32) -> bool) -> View {
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        let (v, level) = c.look();
        if done(&v, level) {
            return v;
        }
        assert!(Instant::now() < until, "never {what}; last: {v:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_live(c: &Controller) -> View {
    wait_for(c, "live with sound", |v, level| {
        v.screen == Screen::Live && level > 0.1
    })
}

fn wait_pairing(c: &Controller) {
    wait_for(c, "pairing", |v, _| {
        matches!(v.screen, Screen::Pairing { .. })
    });
}

#[test]
fn first_run_asks_for_an_output_and_calls_nobody() {
    let _turn = setup();
    let phone = paired_phone();
    let c = controller();
    std::thread::sleep(Duration::from_millis(500));
    let v = c.view();
    assert_eq!(v.screen, Screen::ChooseOutput { missing: None });
    assert_eq!((v.output, v.phone), (None, None));
    let ids: Vec<_> = c.outputs().unwrap().into_iter().map(|o| o.id).collect();
    assert_eq!(ids, ["cable", "speakers"], "cables first");

    c.choose_output("cable", false).unwrap();
    let v = wait_live(&c);
    assert_eq!(v.listen_to.as_deref(), Some("CABLE Output"));
    assert_eq!(v.phone.as_deref(), Some("Test phone"));
    c.shut_down();
    phone.stop();
}

#[test]
fn a_missing_output_is_asked_for_again() {
    let _turn = setup();
    store::save_output("unplugged").unwrap();
    let c = controller();
    let screen = c.view().screen;
    assert!(
        matches!(screen, Screen::ChooseOutput { missing: Some(_) }),
        "{screen:?}"
    );
    // It comes back: looking again is enough.
    DEVICES
        .lock()
        .unwrap()
        .push(device("unplugged", "Other Cable", true));
    c.retry();
    assert_eq!(c.view().screen, Screen::NoPhone);
    c.shut_down();
}

#[test]
fn nothing_pairs_until_asked() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    let phone = new_phone();
    let c = controller();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(c.view().screen, Screen::NoPhone);
    assert!(
        phone.door.pair_view().code.is_none(),
        "the phone was called"
    );

    c.pair();
    wait_pairing(&c);
    c.answer_pairing(true);
    answer(&phone, true);
    wait_live(&c);
    let phones = c.phones().unwrap();
    assert_eq!(phones.len(), 1);
    assert_eq!(phones[0].name, "Test phone");

    c.forget(&phones[0].id).unwrap();
    assert_eq!(c.view().screen, Screen::NoPhone);
    c.shut_down();
    phone.stop();
}

#[test]
fn pairing_ends_even_when_the_phone_is_muted() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    let phone = new_phone();
    phone.shared.muted.store(true, Ordering::SeqCst);
    let c = controller();
    c.pair();
    wait_pairing(&c);
    c.answer_pairing(true);
    answer(&phone, true);
    wait_for(&c, "muted on the phone", |v, _| {
        v.screen == Screen::PhoneMuted
    });
    phone.stop();

    // From here on only the paired phone may be called, not a stranger.
    let stranger = new_phone();
    c.set_quality("high").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        stranger.door.pair_view().code.is_none(),
        "the stranger was called"
    );
    assert_eq!(c.view().screen, Screen::Searching);
    c.shut_down();
    stranger.stop();
}

#[test]
fn a_stranger_is_not_called_while_the_known_phone_is_away() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    store::save(Identity::generate().public, "My phone").unwrap();
    let stranger = new_phone();
    let c = controller();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(c.view().screen, Screen::Searching);
    assert!(
        stranger.door.pair_view().code.is_none(),
        "the stranger was called"
    );
    c.shut_down();
    stranger.stop();
}

#[test]
fn muting_survives_a_quality_change() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    let phone = paired_phone();
    let c = controller();
    wait_live(&c);
    c.set_muted(true);
    c.set_quality("high").unwrap();
    let v = wait_for(&c, "live again", |v, _| {
        v.screen == Screen::Live && v.delay_ms.is_some()
    });
    assert!(v.muted);
    assert_eq!(v.quality, "high");
    for _ in 0..20 {
        assert_eq!(c.look().1, 0.0, "sound while muted");
        std::thread::sleep(Duration::from_millis(20));
    }
    c.set_muted(false);
    wait_live(&c);
    assert_eq!(store::quality().unwrap().as_deref(), Some("high"));
    c.shut_down();
    phone.stop();
}

#[test]
fn changing_output_during_pairing_does_not_block() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    let phone = new_phone();
    let c = controller();
    c.pair();
    wait_pairing(&c);
    // Our yes is in but the phone has not answered, so the engine is stuck
    // waiting for it.
    c.answer_pairing(true);
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    c.choose_output("speakers", true).unwrap();
    c.view();
    assert!(t.elapsed() < Duration::from_millis(50), "{:?}", t.elapsed());
    let t = Instant::now();
    c.shut_down();
    assert!(
        t.elapsed() < Duration::from_millis(700),
        "{:?}",
        t.elapsed()
    );
    answer(&phone, false);
    phone.stop();
}

#[test]
fn fine_tuning_leaves_the_preset() {
    let _turn = setup();
    let c = controller();
    assert_eq!(c.view().preset.as_deref(), Some("calls"));
    let saved = |want: &mic_dsp::Settings| {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let words = store::effects().unwrap().unwrap_or_default();
            if !words.is_empty() && effects::from_words(&words) == *want {
                return;
            }
            assert!(Instant::now() < until, "saved: {words}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    for p in mic_dsp::Preset::ALL {
        c.set_preset(p.name()).unwrap();
        saved(&p.settings());
        assert_eq!(c.view().preset.as_deref(), Some(p.name()));
    }
    c.set_preset("gaming").unwrap();
    c.set_effect("gain", "3").unwrap();
    let v = c.view();
    assert_eq!((v.preset, v.effects.gain_db), (None, 3.0));
    saved(&mic_dsp::Settings {
        gain_db: 3.0,
        ..mic_dsp::Preset::Gaming.settings()
    });
    assert!(c.set_effect("gain", "loud").is_err());
    c.shut_down();
}

#[test]
fn speakers_need_an_explicit_yes() {
    let _turn = setup();
    let c = controller();
    let why = c.choose_output("speakers", false).unwrap_err().to_string();
    assert!(why.contains("real speakers"), "{why}");
    assert_eq!(store::output().unwrap(), None);
    c.choose_output("speakers", true).unwrap();
    assert_eq!(store::output().unwrap().as_deref(), Some("speakers"));
    c.shut_down();
}

#[test]
fn disconnecting_hangs_up_and_stays_that_way() {
    let _turn = setup();
    store::save_output("cable").unwrap();
    let phone = paired_phone();
    let c = controller();
    wait_live(&c);

    c.disconnect();
    assert_eq!(c.view().screen, Screen::Disconnected);
    let until = Instant::now() + Duration::from_secs(5);
    while phone.shared.view.lock().unwrap().live {
        assert!(Instant::now() < until, "the phone kept its microphone open");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Changing things meanwhile does not call the phone.
    c.set_quality("high").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(c.view().screen, Screen::Disconnected);
    assert!(!phone.shared.view.lock().unwrap().live);

    c.connect();
    wait_live(&c);
    c.shut_down();
    phone.stop();
}
