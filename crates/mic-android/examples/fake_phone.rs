//! Pretends to be the phone on this PC, so `mic-cli connect` can be tested.
//! Answers on 127.0.0.1 only and plays a steady tone. Like a real phone it
//! keeps its identity and paired PCs between runs (in plain files in the temp
//! folder: it is a fake). Pairing is open whenever no PC is paired, and the
//! fake person always says the code matches. Pass --reset to start over.
//! The optional argument is the loudness, 0 to 1.

use std::net::{TcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mic_android::engine::{Door, Microphone, Saved, Shared, Sink, run, serve};
use mic_link::Identity;

struct Tone(f32);
struct Open(Arc<AtomicBool>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        println!("microphone closed");
    }
}

impl Microphone for Tone {
    type Open = Open;

    fn open(&self, mut sink: Sink) -> Result<(Open, String), String> {
        println!("microphone opened");
        let level = self.0;
        let closed = Arc::new(AtomicBool::new(false));
        let stop = closed.clone();
        std::thread::spawn(move || {
            let (start, mut n) = (Instant::now(), 0usize);
            while !stop.load(Ordering::Relaxed) {
                let due = (start.elapsed().as_secs_f64() * 48_000.0) as usize;
                let audio: Vec<f32> = (n..due)
                    .map(|i| {
                        (i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() as f32 * level
                    })
                    .collect();
                n = due;
                sink.push(&audio);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Ok((Open(closed), "fake".into()))
    }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let level = args.iter().find_map(|a| a.parse().ok()).unwrap_or(0.5);
    let dir = std::env::temp_dir().join("fake-phone");
    if args.iter().any(|a| a == "--reset") {
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(&dir)?;
    let id_file = dir.join("identity.bin");
    let identity = match std::fs::read(&id_file)
        .ok()
        .and_then(|b| <[u8; 64]>::try_from(b).ok())
    {
        Some(b) => Identity::from_bytes(&b),
        None => {
            let id = Identity::generate();
            std::fs::write(&id_file, id.to_bytes())?;
            id
        }
    };
    let pcs_file = dir.join("pcs.bin");
    let known: Vec<Saved> = std::fs::read(&pcs_file)
        .unwrap_or_default()
        .as_chunks::<32>()
        .0
        .iter()
        .map(|k| Saved {
            key: *k,
            name: "PC".into(),
        })
        .collect();
    // Only this PC, unless asked: with --lan it can be found like a real one.
    let here = if args.iter().any(|a| a == "--lan") {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let socket = UdpSocket::bind((here, mic_link::PORT))?;
    let listener = TcpListener::bind((here, mic_link::PORT))?;
    let door = Arc::new(Door::new(identity, "Fake phone", known));
    let shared = Arc::new(Shared::default());
    println!("Fake phone {} on {here}", door.fingerprint());
    // Announced like the real app. Windows gives this PC's network address,
    // where the fake phone listens only with --lan. Without it `mic-cli find`
    // sees it, but connecting needs --phone 127.0.0.1.
    #[cfg(windows)]
    let _advert = mic_win::discover::advertise(
        &format!("Fake phone.{}.local", mic_link::SERVICE),
        mic_link::PORT,
        &[("id", &door.fingerprint()), ("v", "1")],
    )
    .map_err(|e| eprintln!("could not announce: {e}"))
    .ok();
    {
        let (door, shared) = (door.clone(), shared.clone());
        std::thread::spawn(move || serve(listener, door, shared));
    }
    {
        let door = door.clone();
        std::thread::spawn(move || {
            let mut shown = None;
            loop {
                if !door.pair_view().open && door.known().is_empty() {
                    door.open_pairing();
                }
                let code = door.pair_view().code;
                if code.is_some() && code != shown {
                    let (c, pc) = code.clone().unwrap();
                    println!(
                        "{pc} wants to pair, code {}: saying yes",
                        mic_link::show_code(c)
                    );
                    door.answer(c, true);
                }
                let keys: Vec<u8> = door.known().iter().flat_map(|s| s.key).collect();
                if std::fs::read(&pcs_file).unwrap_or_default() != keys {
                    let _ = std::fs::write(&pcs_file, &keys);
                }
                shown = code;
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    }
    run(&socket, &Tone(level), &shared, &door);
    Ok(())
}
