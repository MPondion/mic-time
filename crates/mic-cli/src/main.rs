//! Command-line sender, receiver and self-test. Proves the audio path without
//! any interface. `connect` talks to the phone over the encrypted, paired link;
//! `send` and `receive` are unencrypted local tests of the PC audio path.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use mic_codec::{Decoder, Encoder, Quality};
use mic_core::packet::{AudioPacket, FrameLen, MAX_AUDIO, MAX_PACKET};
use mic_core::playout::{DelayPreset, Playout, Stats};
use mic_dsp::{Controls, Gate, Meter, Preset, Processed, Settings as Effects, Steady};
use mic_link::MAX_DATAGRAM;
use mic_net::{Hello, PhoneState, Settings, Status, TIMEOUT_US};
use mic_pc::store as keys;
use mic_win::{DeviceInfo, Error, Stream};

type Result<T> = std::result::Result<T, Error>;

const HELP: &str = "\
mic-cli devices
mic-cli connect  --phone ADDRESS --output NAME [--seconds N]
mic-cli phones   list paired phones and this PC's fingerprint
mic-cli forget   NAME|FINGERPRINT
mic-cli receive  --output NAME [--bind 127.0.0.1:47800] [--preset low|normal|stable] [--seconds N]
mic-cli send     --to ADDRESS:PORT [--quality low|balanced|high|raw] [--seconds N]
mic-cli selftest --output NAME --input NAME [--signal pulse|tone|silence] [--seconds N]

connect, send and selftest also take:
  --quality low|balanced|high|raw
  --frame 5|10     frame length in milliseconds
  --repeat         send every frame twice
send and selftest also take:
  --jitter MS      random extra delay
  --loss PERCENT   dropped packets
  --ppm N          sender clock error
connect, receive and selftest also take:
  --preset low|normal|stable
  --normal-buffer  do not ask Windows for small buffers
  --speakers NAME|off  output to cancel as echo (default: Windows default output)
connect also takes:
  --log            print levels and delay every 10 seconds
selftest also takes:
  --cable-only     measure the virtual cable without our audio path

Sound effects, for connect and receive. Type the same words while it runs to change them:
  echo on|off            remove what the PC's speakers play (default on)
  steady off|low|medium|high|max
                         remove steady noise such as hiss and fans; keeps learning
                         the room while you are quiet (default medium)
  noise PERCENT          noise suppression strength, 0 is off (default 80)
  gate DB|off            turn down sound quieter than DB, e.g. -45 (default off)
  gain DB                fixed gain (default 0)
  auto on|off            automatic level (default on)
  eq DB,DB,DB,DB,DB      bands at 100, 300, 1k, 3k and 8k Hz (default all 0)
  high-pass HZ|off       remove rumble below HZ (default 80)
  ceiling DB             loudest output (default -1)
  bypass on|off          all effects off except the ceiling, to compare
  sound calls|gaming|recording|raw
                         start from a preset: calls is the default; gaming cleans
                         harder and adds a gate; recording is lighter and leaves
                         the level alone; raw is bypass
connect keeps your last effect settings for next time.
On the command line, put -- in front: --noise 50 --gate -45";

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let options = Options::parse(args)?;
    match command.as_str() {
        "devices" => devices(),
        "connect" => connect(&options),
        "phones" => list_phones(),
        "find" => find_phones(),
        "forget" => {
            let which = options
                .positional()
                .ok_or("say which phone: mic-cli forget NAME")?;
            match keys::forget(&which)? {
                0 => Err(format!("no saved phone is called '{which}'").into()),
                n => {
                    println!("Forgot {n} phone(s). Pairing is needed to connect again.");
                    Ok(())
                }
            }
        }
        "receive" => receive(&options),
        "send" => {
            let to: SocketAddr = options.need("to")?.parse()?;
            let sender = Sender::new(&options)?;
            sender.run(
                to,
                Instant::now(),
                &AtomicBool::new(false),
                &Mutex::default(),
            )
        }
        "selftest" => selftest(&options),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    }
}

struct Options(HashMap<String, String>);

impl Options {
    const FLAGS: &[&str] = &["repeat", "normal-buffer", "cable-only", "log"];
    const VALUES: &[&str] = &[
        "echo",
        "steady",
        "speakers",
        "noise",
        "gate",
        "gain",
        "auto",
        "eq",
        "high-pass",
        "ceiling",
        "bypass",
        "sound",
        "output",
        "input",
        "bind",
        "to",
        "preset",
        "quality",
        "seconds",
        "signal",
        "frame",
        "jitter",
        "loss",
        "ppm",
        "phone",
    ];

    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut found = HashMap::new();
        while let Some(a) = args.next() {
            let Some(name) = a.strip_prefix("--") else {
                // One plain word is allowed, as in `forget Galaxy`.
                if found.insert("_".to_owned(), a.clone()).is_some() {
                    return Err(format!("unexpected '{a}'").into());
                }
                continue;
            };
            let value = if Self::FLAGS.contains(&name) {
                String::new()
            } else if Self::VALUES.contains(&name) {
                args.next().ok_or(format!("--{name} needs a value"))?
            } else {
                return Err(format!("unknown option --{name}\n\n{HELP}").into());
            };
            found.insert(name.to_owned(), value);
        }
        Ok(Self(found))
    }

    fn positional(&self) -> Option<String> {
        self.0.get("_").cloned()
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn need(&self, name: &str) -> Result<&str> {
        Ok(self.get(name).ok_or(format!("--{name} is required"))?)
    }

    fn number(&self, name: &str, default: f64) -> Result<f64> {
        self.get(name).map_or(Ok(default), |v| {
            v.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("--{name} must be a number").into())
        })
    }

    fn preset(&self) -> Result<DelayPreset> {
        match self.get("preset").unwrap_or("normal") {
            "low" => Ok(DelayPreset::LowLatency),
            "normal" => Ok(DelayPreset::Normal),
            "stable" => Ok(DelayPreset::Stable),
            other => Err(format!("unknown preset '{other}'").into()),
        }
    }

    /// Effect settings from the command line, on top of `base`.
    fn effects(&self, base: Effects) -> Result<Effects> {
        let mut e = match self.get("sound") {
            Some(name) => preset(name)?,
            None => base,
        };
        for name in EFFECTS {
            if let Some(v) = self.get(name) {
                set_effect(&mut e, name, v)?;
            }
        }
        Ok(e)
    }

    /// How the sound is packed, checked so it always fits in a packet.
    fn settings(&self) -> Result<Settings> {
        let quality = match self.get("quality").unwrap_or("balanced") {
            "low" => Quality::Low,
            "balanced" => Quality::Balanced,
            "high" => Quality::High,
            "raw" => Quality::Uncompressed,
            other => return Err(format!("unknown quality '{other}'").into()),
        };
        let frame = match self.get("frame").unwrap_or("10") {
            "5" => FrameLen::Ms5,
            "10" => FrameLen::Ms10,
            _ => return Err("--frame must be 5 or 10".into()),
        };
        let repeat = self.get("repeat").is_some();
        if repeat && quality == Quality::Uncompressed && frame == FrameLen::Ms10 {
            return Err("--repeat with raw audio needs --frame 5".into());
        }
        Ok(Settings {
            quality,
            frame,
            repeat,
        })
    }
}

fn devices() -> Result<()> {
    for (title, list) in [
        ("Outputs", mic_win::outputs()?),
        ("Inputs", mic_win::inputs()?),
    ] {
        println!("{title}");
        for d in list {
            let mark = if d.is_virtual { "virtual" } else { "" };
            let period = mic_win::period_range(&d.id).map_or("unknown".into(), |(min, def, _)| {
                format!("{:.1} ms, smallest {:.1} ms", ms(def), ms(min))
            });
            println!("  {:<52} {mark:<8} buffer {period}", d.name);
        }
    }
    Ok(())
}

fn ms(samples: u32) -> f64 {
    f64::from(samples) / 48.0
}

/// Finds one device by part of its name. Refuses to guess between several.
fn pick(list: Vec<DeviceInfo>, name: &str) -> Result<DeviceInfo> {
    let wanted = name.to_lowercase();
    let mut hits: Vec<_> = list
        .into_iter()
        .filter(|d| d.name.to_lowercase().contains(&wanted))
        .collect();
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => Err(format!("no device matches '{name}'").into()),
        _ => {
            let names: Vec<_> = hits.iter().map(|d| d.name.as_str()).collect();
            Err(format!("'{name}' matches several: {}", names.join("; ")).into())
        }
    }
}

// ---------------------------------------------------------------- effects

const EFFECTS: [&str; 10] = [
    "echo",
    "steady",
    "noise",
    "gate",
    "gain",
    "auto",
    "eq",
    "high-pass",
    "ceiling",
    "bypass",
];

fn preset(name: &str) -> Result<Effects> {
    Preset::from_name(name)
        .map(Preset::settings)
        .ok_or_else(|| "sound takes calls, gaming, recording or raw".into())
}

/// The settings as the same words a person would type, one per line.
fn effect_words(e: &Effects) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    let steady = match e.steady {
        Steady::Off => "off",
        Steady::Low => "low",
        Steady::Moderate => "medium",
        Steady::High => "high",
        Steady::VeryHigh => "max",
    };
    let eq: Vec<String> = e.eq_db.iter().map(|b| b.to_string()).collect();
    [
        format!("echo {}", on(e.echo)),
        format!("steady {steady}"),
        format!("noise {}", e.noise * 100.0),
        format!(
            "gate {}",
            e.gate.map_or("off".into(), |g| g.threshold_db.to_string())
        ),
        format!("gain {}", e.gain_db),
        format!("auto {}", on(e.auto_level)),
        format!("eq {}", eq.join(",")),
        format!(
            "high-pass {}",
            e.high_pass_hz.map_or("off".into(), |f| f.to_string())
        ),
        format!("ceiling {}", e.ceiling_db),
        format!("bypass {}", on(e.bypass)),
    ]
    .iter()
    .map(|l| l.clone() + "\n")
    .collect()
}

/// Reads saved words back. Lines that no longer make sense are skipped, so an
/// old or hand-edited file never stops the microphone from starting.
fn effects_from_words(text: &str) -> Effects {
    let mut e = Effects::default();
    for line in text.lines() {
        if let Some((name, value)) = line.trim().split_once(' ') {
            let mut next = e;
            if set_effect(&mut next, name, value.trim()).is_ok() {
                e = next;
            }
        }
    }
    e
}

/// Changes one effect setting from words like `gate -45`.
fn set_effect(e: &mut Effects, name: &str, value: &str) -> Result<()> {
    let number = |v: &str| -> Result<f32> {
        v.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("'{v}' is not a number").into())
    };
    let switch = |v: &str| -> Result<bool> {
        match v {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("{name} takes on or off").into()),
        }
    };
    match name {
        "echo" => e.echo = switch(value)?,
        "steady" => {
            e.steady = match value {
                "off" => Steady::Off,
                "low" => Steady::Low,
                "medium" => Steady::Moderate,
                "high" => Steady::High,
                "max" => Steady::VeryHigh,
                _ => return Err("steady takes off, low, medium, high or max".into()),
            }
        }
        "noise" => e.noise = number(value)? / 100.0,
        "gate" if value == "off" => e.gate = None,
        "gate" => {
            e.gate = Some(Gate {
                threshold_db: number(value)?,
                ..e.gate.unwrap_or(Gate {
                    threshold_db: -45.0,
                    release_ms: 200.0,
                    range_db: 30.0,
                })
            });
        }
        "gain" => e.gain_db = number(value)?,
        "auto" => e.auto_level = switch(value)?,
        "eq" => {
            let bands: Vec<f32> = value.split(',').map(number).collect::<Result<_>>()?;
            e.eq_db = bands
                .try_into()
                .map_err(|_| "eq takes five numbers, like 0,2,0,3,1")?;
        }
        "high-pass" if value == "off" => e.high_pass_hz = None,
        "high-pass" => e.high_pass_hz = Some(number(value)?),
        "ceiling" => e.ceiling_db = number(value)?,
        "bypass" => e.bypass = switch(value)?,
        _ => return Err(format!("unknown effect '{name}'").into()),
    }
    *e = e.clamped();
    Ok(())
}

fn describe(e: &Effects) -> String {
    if e.bypass {
        return format!("effects bypassed, ceiling {} dB", e.ceiling_db);
    }
    let gate = e
        .gate
        .map_or("off".into(), |g| format!("{} dB", g.threshold_db));
    let high = e.high_pass_hz.map_or("off".into(), |f| format!("{f} Hz"));
    let steady = match e.steady {
        Steady::Off => "off",
        Steady::Low => "low",
        Steady::Moderate => "medium",
        Steady::High => "high",
        Steady::VeryHigh => "max",
    };
    format!(
        "echo {}, steady {steady}, noise {:.0}%, gate {gate}, gain {} dB, auto {}, eq {:?}, high-pass {high}, ceiling {} dB",
        if e.echo { "on" } else { "off" },
        e.noise * 100.0,
        e.gain_db,
        if e.auto_level { "on" } else { "off" },
        e.eq_db,
        e.ceiling_db
    )
}

/// Typed requests the main loop answers.
#[derive(Default)]
struct Asked {
    status: AtomicBool,
    quit: AtomicBool,
}

/// Every line typed into the console. One thread reads them all, so a prompt
/// that gives up never leaves a reader behind to swallow the next line.
fn typed() -> &'static Mutex<mpsc::Receiver<String>> {
    static LINES: OnceLock<Mutex<mpsc::Receiver<String>>> = OnceLock::new();
    LINES.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(std::result::Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Mutex::new(rx)
    })
}

/// Reads effect changes typed into the console while audio plays.
/// `remember` saves every change, so the next connect starts the same way.
fn type_to_adjust(mut controls: Controls, mut effects: Effects, remember: bool) -> Arc<Asked> {
    let asked = Arc::new(Asked::default());
    let shared = asked.clone();
    println!("Effects: {}", describe(&effects));
    if remember {
        println!("Changes are kept for next time. 'sound calls' goes back to the defaults.");
    }
    println!("Type a change, like 'noise 50' or 'gate -45', then Enter.");
    println!("Also: 'status' for levels and delay, 'help' for every effect, 'quit' to stop.");
    std::thread::spawn(move || {
        let lines = typed().lock().unwrap();
        for line in lines.iter() {
            let mut words = line.split_whitespace();
            let name = words.next().unwrap_or_default();
            match name {
                "" => continue,
                "status" => {
                    shared.status.store(true, Ordering::Relaxed);
                    continue;
                }
                "quit" | "exit" | "stop" => {
                    shared.quit.store(true, Ordering::Relaxed);
                    continue;
                }
                "help" => {
                    let start = HELP.find("Sound effects").unwrap_or(0);
                    println!("{}", &HELP[start..]);
                    continue;
                }
                _ => {}
            }
            let Some(value) = words.next() else {
                println!("'{name}' needs a value, like '{name} 50'. Type 'help' for the list.");
                continue;
            };
            let mut next = effects;
            let changed = if name == "sound" {
                preset(value).map(|p| next = p)
            } else {
                set_effect(&mut next, name, value)
            };
            match changed {
                Ok(()) if controls.set(next) => {
                    effects = next;
                    println!("Effects: {}", describe(&effects));
                    if remember && let Err(e) = keys::save_effects(&effect_words(&effects)) {
                        println!("Could not keep this for next time: {e}");
                    }
                }
                Ok(()) => println!("Too fast, try again"),
                Err(e) => println!("{e}"),
            }
        }
    });
    asked
}

// ---------------------------------------------------------------- sending

#[derive(Clone, Copy, PartialEq)]
enum Signal {
    /// A short beep every second, for measuring delay.
    Pulse,
    /// A steady tone, for finding gaps and clicks.
    Tone,
    /// Nothing, to hear what else is using the cable.
    Silence,
}

const TONE_HZ: f64 = 440.0;
const LEVEL: f64 = 0.5;

impl Signal {
    fn sample(self, n: u64) -> f32 {
        let wave = |hz: f64| (n as f64 * hz * std::f64::consts::TAU / 48_000.0).sin() * LEVEL;
        match self {
            Signal::Tone => wave(TONE_HZ) as f32,
            Signal::Pulse if n % 48_000 < 480 => wave(2_000.0) as f32,
            Signal::Pulse | Signal::Silence => 0.0,
        }
    }
}

struct Sender {
    quality: Quality,
    frame: FrameLen,
    repeat: bool,
    jitter_ms: f64,
    loss: f64,
    ppm: f64,
    seconds: f64,
    signal: Signal,
}

impl Sender {
    fn new(o: &Options) -> Result<Self> {
        let Settings {
            quality,
            frame,
            repeat,
        } = o.settings()?;
        let signal = match o.get("signal").unwrap_or("pulse") {
            "pulse" => Signal::Pulse,
            "tone" => Signal::Tone,
            "silence" => Signal::Silence,
            other => return Err(format!("unknown signal '{other}'").into()),
        };
        Ok(Self {
            quality,
            frame,
            repeat,
            jitter_ms: o.number("jitter", 0.0)?.max(0.0),
            loss: o.number("loss", 0.0)? / 100.0,
            ppm: o.number("ppm", 0.0)?,
            seconds: o.number("seconds", 30.0)?,
            signal,
        })
    }

    /// Sends in real time. `beeps` collects when each pulse was "spoken".
    fn run(
        &self,
        to: SocketAddr,
        clock: Instant,
        stop: &AtomicBool,
        beeps: &Mutex<Vec<i64>>,
    ) -> Result<()> {
        let local = if to.ip().is_loopback() {
            "127.0.0.1:0"
        } else {
            "0.0.0.0:0"
        };
        let socket = UdpSocket::bind(local)?;
        let mut encoder = Encoder::new(self.quality, self.frame).map_err(|e| e.message())?;
        let n = self.frame.samples();
        let mut pcm = vec![0f32; n];
        let mut audio = [0; MAX_AUDIO];
        let mut previous: Vec<u8> = Vec::new();
        let mut wire = [0; MAX_PACKET];
        let mut waiting: Vec<(i64, Vec<u8>)> = Vec::new();
        let mut random = Random(clock.elapsed().as_nanos() as u64 | 1);
        let start = micros(clock);
        let real = 1e6 / 48_000.0 / (1.0 + self.ppm * 1e-6);

        for seq in 0u32.. {
            let first = u64::from(seq) * n as u64;
            if stop.load(Ordering::Relaxed) || first as f64 / 48_000.0 > self.seconds {
                break;
            }
            for (i, s) in pcm.iter_mut().enumerate() {
                let at = first + i as u64;
                *s = self.signal.sample(at);
                if self.signal == Signal::Pulse && at.is_multiple_of(48_000) {
                    beeps
                        .lock()
                        .unwrap()
                        .push(start + (at as f64 * real) as i64);
                }
            }
            // A real microphone delivers a frame only once it is complete.
            let due = start + ((first + n as u64) as f64 * real) as i64;
            loop {
                let now = micros(clock);
                waiting.retain(|(at, data)| {
                    let send = *at <= now;
                    if send {
                        let _ = socket.send_to(data, to);
                    }
                    !send
                });
                if now >= due {
                    break;
                }
                let next = waiting.iter().map(|w| w.0).fold(due, i64::min);
                std::thread::sleep(Duration::from_micros((next - now).max(0) as u64));
            }
            let len = encoder.encode(&pcm, &mut audio).map_err(|e| e.message())?;
            let size = AudioPacket {
                codec: self.quality.codec(),
                frame: self.frame,
                seq,
                capture_time: first as u32,
                audio: &audio[..len],
                previous: (self.repeat && !previous.is_empty()).then_some(&previous[..]),
            }
            .write(&mut wire)
            .map_err(|e| format!("packet: {e:?}"))?;
            previous.clear();
            previous.extend_from_slice(&audio[..len]);
            if random.next() >= self.loss {
                let late = (random.next() * self.jitter_ms * 1_000.0) as i64;
                waiting.push((due + late, wire[..size].to_vec()));
            }
        }
        Ok(())
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn micros(clock: Instant) -> i64 {
    clock.elapsed().as_micros() as i64
}

// -------------------------------------------------------------- receiving

struct Datagram {
    at: i64,
    len: usize,
    data: [u8; MAX_PACKET],
}

struct Receiver {
    stream: Stream,
    /// What the speakers play, for echo cancellation. Stops when dropped.
    _speakers: Option<Stream>,
    address: SocketAddr,
    stats: Arc<Mutex<Stats>>,
    /// Longest the audio thread spent filling one buffer, in microseconds.
    slowest: Arc<AtomicU64>,
    meter: Arc<Meter>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Receiver {
    /// Plays whatever audio arrives on `socket`. Phone statuses go to `link`.
    fn start(
        o: &Options,
        socket: UdpSocket,
        clock: Instant,
        link: Option<Arc<Link>>,
        effects: Effects,
    ) -> Result<(Self, Controls)> {
        let device = pick(mic_win::outputs()?, o.need("output")?)?;
        if !device.is_virtual {
            return Err(format!(
                "'{}' looks like real speakers, so you would hear the microphone",
                device.name
            )
            .into());
        }
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        let address = socket.local_addr()?;
        let (mut queue, mut packets) = rtrb::RingBuffer::<Datagram>::new(128);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut data = [0; MAX_PACKET];
                let mut opened = [0; MAX_DATAGRAM];
                while !stop.load(Ordering::Relaxed) {
                    // Oversized datagrams come back as errors here and are dropped.
                    let Ok((len, _)) = socket.recv_from(&mut data) else {
                        continue;
                    };
                    let at = micros(clock);
                    let Some(link) = &link else {
                        let _ = queue.push(Datagram { at, len, data });
                        continue;
                    };
                    // From the phone: only what opens with the current session counts.
                    let mut inner = [0; MAX_PACKET];
                    let len = {
                        let mut session = link.session.lock().unwrap();
                        match session
                            .as_mut()
                            .and_then(|s| s.open(&data[..len], &mut opened))
                        {
                            Some(i) => {
                                inner[..i.len()].copy_from_slice(i);
                                i.len()
                            }
                            None => continue,
                        }
                    };
                    if let Some(s) = Status::parse(&inner[..len]) {
                        link.answered(s, at);
                        continue;
                    }
                    let _ = queue.push(Datagram {
                        at,
                        len,
                        data: inner,
                    });
                }
            })
        };
        let preset = o.preset()?;
        let (chain, controls, mut speakers) = mic_dsp::chain(effects);
        let meter = controls.meter.clone();
        // Echo cancellation listens to the speakers. Never to our own output,
        // which would cancel the voice itself.
        let heard = match o.get("speakers") {
            Some("off") => None,
            Some(name) => Some(pick(mic_win::outputs()?, name)?),
            None => Some(mic_win::default_output()?),
        }
        .filter(|s| s.id != device.id);
        let speaker_stream = match &heard {
            Some(s) => {
                let stream = mic_win::record_output(&s.id, move |a| speakers.push(a))?;
                println!("Echo cancellation listens to {}", s.name);
                Some(stream)
            }
            None => {
                println!("Echo cancellation has no speakers to listen to");
                None
            }
        };
        let decoder = Processed {
            decoder: Decoder::new().map_err(|e| e.message())?,
            chain,
        };
        let stats = Arc::new(Mutex::new(Stats::default()));
        let slowest = Arc::new(AtomicU64::new(0));
        let (shared, worst) = (stats.clone(), slowest.clone());
        let small = o.get("normal-buffer").is_none();
        let stream = mic_win::play(&device.id, small, move |info| {
            let mut playout = Playout::new(decoder, preset, info.period_us());
            move |out: &mut [f32]| {
                let began = micros(clock);
                while let Ok(d) = packets.pop() {
                    if let Ok(p) = AudioPacket::parse(&d.data[..d.len]) {
                        playout.push(&p, d.at);
                    }
                }
                playout.pull(out, began);
                // Never wait for the reader: skip this update if it is busy.
                if let Ok(mut s) = shared.try_lock() {
                    *s = playout.stats();
                }
                worst.fetch_max((micros(clock) - began) as u64, Ordering::Relaxed);
            }
        })?;
        println!(
            "Playing into {} with {:.1} ms buffers{}",
            device.name,
            stream.info.period as f64 / 48.0,
            if stream.info.low_latency {
                " (small-buffer mode)"
            } else {
                ""
            }
        );
        let receiver = Self {
            stream,
            _speakers: speaker_stream,
            address,
            stats,
            slowest,
            meter,
            stop,
            thread: Some(thread),
        };
        Ok((receiver, controls))
    }

    fn report(&self, seconds: u64) {
        let s = *self.stats.lock().unwrap();
        println!(
            "{seconds:>5}s  wait {:>5.1} ms (target {:>5.1})  speed {:>+6.0} ppm  received {}  lost {}  repaired {}  late {}  ran dry {}  skipped {}  added {}",
            s.wait_us as f64 / 1e3,
            s.target_us as f64 / 1e3,
            s.correction_ppm,
            s.received,
            s.lost,
            s.repaired,
            s.late,
            s.underruns,
            s.skipped,
            s.inserted,
        );
        let m = self.meter.read();
        let db = |v: f32| 20.0 * v.max(1e-6).log10();
        println!(
            "        level in {:.0} dB, out {:.0} dB  automatic gain {:+.1} dB  gate {}  voice {}",
            db(m.input_peak),
            db(m.output_peak),
            m.auto_gain_db,
            if m.gate_open { "open" } else { "closed" },
            if m.voice { "yes" } else { "no" },
        );
        let echo = if m.echo_cancelled_db.is_finite() {
            format!("{:.0} dB", m.echo_cancelled_db)
        } else {
            "still learning".into()
        };
        println!(
            "        background {:.0} dB  echo removed {echo}",
            m.background_db
        );
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn receive(o: &Options) -> Result<()> {
    let clock = Instant::now();
    let effects = o.effects(Effects::default())?;
    let (receiver, controls) = Receiver::start(
        o,
        UdpSocket::bind(o.get("bind").unwrap_or("127.0.0.1:47800"))?,
        clock,
        None,
        effects,
    )?;
    let asked = type_to_adjust(controls, effects, false);
    println!("Listening on {}. Not encrypted.", receiver.address);
    let seconds = o.number("seconds", f64::MAX)?;
    watch(&receiver, clock, seconds, Some(&asked))
}

/// Latest word from the phone.
#[derive(Default)]
struct Link {
    /// Status, when it arrived, and the round trip in microseconds.
    last: Mutex<Option<(Status, i64, i64)>>,
    /// The encrypted session, replaced on every reconnect.
    session: Mutex<Option<mic_link::Session>>,
}

impl Link {
    fn answered(&self, s: Status, at: i64) {
        let trip = i64::from((at as u32).wrapping_sub(s.stamp));
        *self.last.lock().unwrap() = Some((s, at, trip));
    }
}

/// What phones running the app answer on the network.
fn search() -> Result<Vec<mic_win::discover::Found>> {
    let service = format!("{}.local", mic_link::SERVICE);
    mic_win::discover::browse(&service, std::time::Duration::from_secs(2))
}

fn find_phones() -> Result<()> {
    println!("Looking for phones for 2 seconds...");
    let found = search()?;
    if found.is_empty() {
        println!(
            "None found. Is the app started on the phone, on the same Wi-Fi? Some networks block finding devices: then use connect --phone ADDRESS."
        );
        return Ok(());
    }
    let paired: Vec<String> = keys::phones()?
        .iter()
        .map(|p| mic_link::fingerprint(&p.key))
        .collect();
    for f in &found {
        let id = f.prop("id").unwrap_or("?");
        let mark = if paired.iter().any(|p| p == id) {
            "paired"
        } else {
            "not paired"
        };
        println!("  {}  {}  {}  {}", f.name, f.addr, id, mark);
    }
    Ok(())
}

/// The address of the phone to call when none is given: a paired phone found
/// on the network, or the only phone found when none is paired yet.
fn choose_phone() -> Result<IpAddr> {
    println!("Looking for your phone...");
    let found = search()?;
    let paired: Vec<String> = keys::phones()?
        .iter()
        .map(|p| mic_link::fingerprint(&p.key))
        .collect();
    let mine: Vec<_> = found
        .iter()
        .filter(|f| {
            f.prop("id")
                .is_some_and(|id| paired.iter().any(|p| p == id))
        })
        .collect();
    let pick = match (mine.as_slice(), found.as_slice()) {
        ([one], _) => *one,
        ([], [one]) => one,
        ([], []) => {
            return Err(
                "no phone found. Is the app started, on the same Wi-Fi? Or use --phone ADDRESS"
                    .into(),
            );
        }
        _ => {
            let names: Vec<_> = if mine.is_empty() {
                found.iter().collect()
            } else {
                mine.clone()
            };
            let list: Vec<String> = names
                .iter()
                .map(|f| format!("{} ({})", f.name, f.addr))
                .collect();
            return Err(format!(
                "several phones found: {}. Pick one with --phone ADDRESS",
                list.join(", ")
            )
            .into());
        }
    };
    // Only ever call phones on this network, as the phone itself requires.
    if !mic_net::is_local(pick.addr) {
        return Err(format!("{} announced a non-local address {}", pick.name, pick.addr).into());
    }
    println!("Found {} at {}", pick.name, pick.addr);
    Ok(pick.addr)
}

fn list_phones() -> Result<()> {
    let me = keys::identity()?;
    println!("This PC: {}", mic_link::fingerprint(&me.public));
    let phones = keys::phones()?;
    if phones.is_empty() {
        println!("No paired phones. Open pairing on the phone, then run connect.");
    }
    for p in phones {
        println!("  {}  {}", mic_link::fingerprint(&p.key), p.name);
    }
    Ok(())
}

/// Connects, pairing first if needed. `may_pair` is false on reconnects,
/// which must never stop to ask a question.
/// Reads a person's answer to "does the code match?". A no wins over a yes
/// ("doesn't match"), and anything unclear is asked again rather than guessed.
fn code_answer(line: &str) -> Option<bool> {
    let t = line.trim().to_lowercase();
    let t: String = t
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '\'')
        .collect();
    let words: Vec<&str> = t.split_whitespace().collect();
    let has = |w: &str| words.contains(&w);
    if [
        "no",
        "n",
        "nope",
        "not",
        "doesn't",
        "doesnt",
        "different",
        "wrong",
    ]
    .iter()
    .any(|w| has(w))
    {
        return Some(false);
    }
    if ["yes", "y", "yeah", "yep", "match", "matches", "same"]
        .iter()
        .any(|w| has(w))
    {
        return Some(true);
    }
    None
}

/// Waits up to `within` for a clear yes or no; `None` if time ran out.
fn wait_for_answer(lines: &mpsc::Receiver<String>, within: Duration) -> Option<bool> {
    let until = Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) => match code_answer(&line) {
                Some(yes) => return Some(yes),
                None => println!("Please type yes or no."),
            },
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => return Some(false),
        }
    }
}

fn dial(
    to: SocketAddr,
    me: &mic_link::Identity,
    name: &str,
    may_pair: bool,
) -> mic_link::Result<mic_link::Connected> {
    let phones = keys::phones().unwrap_or_default();
    let c = mic_link::dial(
        to,
        me,
        name,
        |k| phones.iter().any(|p| &p.key == k),
        |code, phone| {
            if !may_pair {
                return false;
            }
            println!(
                "Pairing with {phone}. Check that the phone shows {}.",
                mic_link::show_code(code)
            );
            println!(
                "Does it match? Type yes or no and press Enter, then answer on the phone too."
            );
            match wait_for_answer(&typed().lock().unwrap(), mic_link::ANSWER_WITHIN) {
                Some(true) => {
                    println!("Now tap It matches on the phone.");
                    true
                }
                Some(false) => false,
                None => {
                    println!(
                        "No answer within a minute, so pairing stopped. Run connect again to retry."
                    );
                    false
                }
            }
        },
    )?;
    if c.newly_paired {
        if let Err(e) = keys::save(c.session.peer_key, &c.session.peer.name) {
            println!("Paired, but could not save the phone ({e}): pairing will be needed again.");
        } else {
            println!("Paired. Next time no code is needed.");
        }
    }
    Ok(c)
}

fn connect(o: &Options) -> Result<()> {
    let phone: IpAddr = match o.get("phone") {
        Some(a) => a.parse()?,
        None => choose_phone()?,
    };
    let to = SocketAddr::new(phone, mic_link::PORT);
    let settings = o.settings()?;
    let seconds = o.number("seconds", f64::MAX)?;
    let me = keys::identity()?;
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
    println!("Calling {phone}...");
    let first = dial(to, &me, &name, true).map_err(|e| match e {
        mic_link::Error::Io(_) => {
            format!("cannot reach {phone}: is the phone app started, and on the same Wi-Fi?")
        }
        e => e.to_string(),
    })?;
    let clock = Instant::now();
    // Connected sockets only accept packets from the phone.
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect(to)?;
    let hello = socket.try_clone()?;
    let link = Arc::new(Link::default());
    println!("Connected to {}, encrypted.", first.session.peer.name);
    *link.session.lock().unwrap() = Some(first.session);
    // Closing this tells the phone we left.
    let mut tcp = Some(first.tcp);
    let saved = keys::effects()?.map_or_else(Effects::default, |t| effects_from_words(&t));
    let effects = o.effects(saved)?;
    if effects != saved {
        keys::save_effects(&effect_words(&effects))?;
    }
    let (receiver, controls) = Receiver::start(o, socket, clock, Some(link.clone()), effects)?;
    let asked = type_to_adjust(controls, effects, true);
    // A steady log makes typing hard, so it is only on when asked for.
    let log = o.get("log").is_some();

    let mut said = String::new();
    let mut next_report = 10;
    let mut contact = micros(clock);
    let mut retry_at = 0;
    let mut tries = 0u32;
    for second in 0u64.. {
        if second as f64 >= seconds {
            break;
        }
        {
            let mut wire = [0; MAX_DATAGRAM];
            let mut session = link.session.lock().unwrap();
            if let Some(s) = session.as_mut() {
                let h = Hello {
                    settings,
                    stamp: micros(clock) as u32,
                };
                if let Ok(n) = s.seal(&h.write(), &mut wire) {
                    let _ = hello.send(&wire[..n]);
                }
            }
        }
        while clock.elapsed() < Duration::from_secs(second + 1) {
            std::thread::sleep(Duration::from_millis(50));
            if asked.quit.load(Ordering::Relaxed) {
                return Ok(());
            }
        }
        if let Some(why) = receiver.stream.failure() {
            return Err(format!("output stopped: {why}").into());
        }
        let now_us = micros(clock);
        let last = *link.last.lock().unwrap();
        let fresh = last.filter(|(_, at, _)| now_us - at < TIMEOUT_US);
        if let Some((_, at, _)) = fresh {
            contact = contact.max(at);
        }
        // Lost: wait out the timeout, then call again, more slowly each time.
        if fresh.is_none() && now_us - contact > TIMEOUT_US && now_us >= retry_at {
            *link.session.lock().unwrap() = None;
            tcp = None;
            match dial(to, &me, &name, false) {
                Ok(c) => {
                    *link.session.lock().unwrap() = Some(c.session);
                    tcp = Some(c.tcp);
                    contact = micros(clock);
                    tries = 0;
                }
                Err(mic_link::Error::Refused(
                    mic_link::Refusal::NotPaired | mic_link::Refusal::PairingRejected,
                )) => {
                    return Err("the phone no longer recognises this PC (it was reset, or forgot this PC). Run connect again to pair".into());
                }
                Err(_) => {
                    let wait = [500_000, 1_000_000, 2_000_000];
                    retry_at =
                        micros(clock) + wait.get(tries as usize).copied().unwrap_or(5_000_000);
                    tries += 1;
                }
            }
        }
        let now = match fresh.map(|(s, _, _)| s) {
            None if tcp.is_none() => "Lost the phone, calling again...",
            None => "No answer. Is the phone app started, and on the same Wi-Fi?",
            Some(s) => match s.state {
                PhoneState::MicFailed => "The phone could not open its microphone",
                PhoneState::Live if s.muted => "Connected, muted",
                PhoneState::Live => "Live",
            },
        };
        if now != said {
            println!("{now}");
            said = now.into();
        }
        let timed = log && clock.elapsed().as_secs() >= next_report;
        if timed || asked.status.swap(false, Ordering::Relaxed) {
            if timed {
                next_report += if next_report < 60 { 10 } else { 60 };
            }
            if fresh.is_none() {
                println!("Not connected, so nothing to measure");
            }
            if let Some((s, _, trip)) = fresh {
                receiver.report(clock.elapsed().as_secs());
                let p = receiver.stats.lock().unwrap().wait_us as f64;
                // 2.5 ms is the codec. The PC's own output and cable come on top.
                let frame = settings.frame.micros() as f64;
                let total = f64::from(s.mic_delay_us) + frame + 2_500.0 + trip as f64 / 2.0 + p;
                println!(
                    "       phone mic {:.1} ms  network round trip {:.1} ms  estimated voice-to-PC {:.0} ms",
                    f64::from(s.mic_delay_us) / 1e3,
                    trip as f64 / 1e3,
                    total / 1e3,
                );
            }
        }
    }
    drop(tcp);
    Ok(())
}

fn watch(receiver: &Receiver, clock: Instant, seconds: f64, asked: Option<&Asked>) -> Result<()> {
    let every = if seconds > 300.0 { 60 } else { 5 };
    let mut next = every;
    while clock.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(why) = receiver.stream.failure() {
            return Err(format!("output stopped: {why}").into());
        }
        if let Some(a) = asked {
            if a.quit.load(Ordering::Relaxed) {
                return Ok(());
            }
            if a.status.swap(false, Ordering::Relaxed) {
                receiver.report(clock.elapsed().as_secs());
            }
        } else if clock.elapsed().as_secs() >= next {
            receiver.report(next);
            next += every;
        }
    }
    Ok(())
}

// --------------------------------------------------------------- self-test

/// What came out of the far end of the virtual cable.
#[derive(Default)]
struct Heard {
    samples: u64,
    peak: f32,
    /// Sum of squares after settling, for the steady level.
    energy: f64,
    /// When each beep started.
    beeps: Vec<i64>,
    quiet: u32,
    /// Tone checker: last two samples, and sudden jumps found.
    last: [f64; 2],
    glitches: Vec<f64>,
    since_glitch: u32,
}

impl Heard {
    fn add(&mut self, audio: &[f32], now: i64, signal: Signal, settle: u64) {
        let k = 2.0 * (TONE_HZ * std::f64::consts::TAU / 48_000.0).cos();
        for (i, s) in audio.iter().enumerate() {
            self.samples += 1;
            self.peak = self.peak.max(s.abs());
            if self.samples > settle {
                self.energy += f64::from(*s).powi(2);
            }
            if signal == Signal::Pulse {
                if s.abs() > 0.05 {
                    if self.quiet > 14_400 {
                        let after = (audio.len() - i) as i64 * 1_000_000 / 48_000;
                        self.beeps.push(now - after);
                    }
                    self.quiet = 0;
                } else {
                    self.quiet = self.quiet.saturating_add(1);
                }
                continue;
            }
            if signal == Signal::Silence {
                continue;
            }
            // A clean tone always satisfies x[n] = k*x[n-1] - x[n-2].
            let x = f64::from(*s);
            let wrong = (x - k * self.last[0] + self.last[1]).abs();
            self.last = [x, self.last[0]];
            self.since_glitch = self.since_glitch.saturating_add(1);
            if self.samples > settle && wrong > 0.02 && self.since_glitch > 2_400 {
                self.glitches.push(self.samples as f64 / 48_000.0);
                self.since_glitch = 0;
            }
        }
    }
}

fn selftest(o: &Options) -> Result<()> {
    let clock = Instant::now();
    let sender = Sender::new(o)?;
    let input = pick(mic_win::inputs()?, o.need("input")?)?;
    let heard = Arc::new(Mutex::new(Heard::default()));
    let signal = sender.signal;
    let capture = {
        let heard = heard.clone();
        mic_win::record(&input.id, move |audio| {
            heard
                .lock()
                .unwrap()
                .add(audio, micros(clock), signal, 2 * 48_000);
        })?
    };
    println!(
        "Recording from {} with {:.1} ms buffers",
        input.name,
        capture.info.period as f64 / 48.0
    );
    let spoken = Arc::new(Mutex::new(Vec::new()));
    let seconds = sender.seconds;
    if o.get("cable-only").is_some() {
        let device = pick(mic_win::outputs()?, o.need("output")?)?;
        if !device.is_virtual {
            return Err("--cable-only needs a virtual cable".into());
        }
        let times = spoken.clone();
        let mut n = 0u64;
        let small = o.get("normal-buffer").is_none();
        let stream = mic_win::play(&device.id, small, move |_| {
            move |out: &mut [f32]| {
                for s in out {
                    if signal == Signal::Pulse && n.is_multiple_of(48_000) {
                        times.lock().unwrap().push(micros(clock));
                    }
                    *s = signal.sample(n);
                    n += 1;
                }
            }
        })?;
        std::thread::sleep(Duration::from_secs_f64(seconds));
        drop(stream);
        return summary(&heard.lock().unwrap(), &spoken.lock().unwrap(), signal);
    }
    // Effects would change the test sound, so only the ceiling stays.
    let plain = Effects {
        bypass: true,
        ceiling_db: 0.0,
        ..Effects::default()
    };
    let (receiver, _) = Receiver::start(o, UdpSocket::bind("127.0.0.1:0")?, clock, None, plain)?;
    let to = receiver.address;
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| -> Result<()> {
        let sending = s.spawn(|| sender.run(to, clock, &stop, &spoken));
        let watched = watch(&receiver, clock, seconds, None);
        stop.store(true, Ordering::Relaxed);
        sending.join().map_err(|_| "sender crashed")??;
        watched
    })?;
    if let Some(why) = capture.failure() {
        return Err(format!("recording stopped: {why}").into());
    }
    drop(capture);

    println!(
        "\nSlowest buffer fill {} us",
        receiver.slowest.load(Ordering::Relaxed)
    );
    summary(&heard.lock().unwrap(), &spoken.lock().unwrap(), signal)
}

fn summary(heard: &Heard, spoken: &[i64], signal: Signal) -> Result<()> {
    println!(
        "Heard {:.1} s, peak level {:.2} (sent {LEVEL:.2})",
        heard.samples as f64 / 48_000.0,
        heard.peak
    );
    if signal == Signal::Silence {
        return Ok(());
    }
    if heard.peak < 0.01 {
        return Err("no sound came out of the cable".into());
    }
    match signal {
        Signal::Silence => {}
        Signal::Tone => {
            let after = heard.samples.saturating_sub(2 * 48_000).max(1);
            let level = (heard.energy / after as f64 * 2.0).sqrt();
            println!("Steady tone level {level:.3}");
            println!("Clicks or gaps in the tone: {}", heard.glitches.len());
            for t in heard.glitches.iter().take(10) {
                println!("  at {t:.2} s");
            }
        }
        Signal::Pulse => {
            let mut delays: Vec<f64> = heard
                .beeps
                .iter()
                .filter_map(|b| {
                    spoken
                        .iter()
                        .rfind(|s| *s < b)
                        .map(|s| (b - s) as f64 / 1e3)
                })
                .collect();
            println!("Beeps sent {}, heard {}", spoken.len(), delays.len());
            let whole = delays.clone();
            delays.sort_by(f64::total_cmp);
            if let (Some(low), Some(high)) = (delays.first(), delays.last()) {
                println!(
                    "Delay, voice to recording app: middle {:.1} ms, range {low:.1} to {high:.1} ms",
                    delays[delays.len() / 2]
                );
                println!(
                    "First {:.1} ms, last {:.1} ms",
                    whole[0],
                    whole[whole.len() - 1]
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_come_back_exactly() {
        let mut odd = Preset::Gaming.settings();
        for (name, value) in [
            ("eq", "-3,1.5,0,4,-12"),
            ("gain", "6.5"),
            ("high-pass", "off"),
            ("steady", "max"),
            ("noise", "35"),
            ("ceiling", "-3"),
        ] {
            set_effect(&mut odd, name, value).unwrap();
        }
        for e in [
            Effects::default(),
            odd,
            Preset::Raw.settings(),
            Preset::Recording.settings(),
        ] {
            assert_eq!(effects_from_words(&effect_words(&e)), e);
        }
    }

    #[test]
    fn a_damaged_saved_file_still_starts() {
        let e = effects_from_words(
            "noise banana\ngate -40\n\u{0}\u{1}junk\neq 1,2\nsteady loud\nauto off",
        );
        let want = Effects {
            gate: Some(Gate {
                threshold_db: -40.0,
                release_ms: 200.0,
                range_db: 30.0,
            }),
            auto_level: false,
            ..Effects::default()
        };
        assert_eq!(e, want);
        assert_eq!(effects_from_words(""), Effects::default());
    }

    #[test]
    fn the_pairing_prompt_gives_up_when_time_runs_out() {
        let (tx, rx) = channel();
        let started = Instant::now();
        assert_eq!(wait_for_answer(&rx, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(2));
        tx.send("hmm".into()).unwrap();
        tx.send("it matches".into()).unwrap();
        assert_eq!(wait_for_answer(&rx, Duration::from_secs(5)), Some(true));
        drop(tx);
        assert_eq!(wait_for_answer(&rx, Duration::from_secs(5)), Some(false));
    }

    #[test]
    fn pairing_answers_are_read_the_way_people_type_them() {
        for yes in [
            "yes",
            "Y",
            " yes\r\n",
            "It matches",
            "matches",
            "match",
            "YES!",
        ] {
            assert_eq!(code_answer(yes), Some(true), "{yes:?}");
        }
        for no in [
            "no",
            "N",
            "it doesn't",
            "doesn't match",
            "does not match",
            "nope",
            "different",
        ] {
            assert_eq!(code_answer(no), Some(false), "{no:?}");
        }
        for unsure in ["", "  ", "maybe", "398 295", "what"] {
            assert_eq!(code_answer(unsure), None, "{unsure:?}");
        }
    }
}
