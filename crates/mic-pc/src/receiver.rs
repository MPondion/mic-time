//! Plays what the phone sends: a network thread opens and queues packets, the
//! output callback decodes, applies the effects and fills the sound card's
//! buffer. Nothing on the audio side waits for anything else.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mic_codec::Decoder;
use mic_core::packet::{AudioPacket, MAX_PACKET};
use mic_core::playout::{DelayPreset, Playout, Stats};
use mic_dsp::{Controls, Meter, Processed};
use mic_link::MAX_DATAGRAM;
use mic_net::Status;
use mic_win::{DeviceInfo, Stream};

use crate::Result;
use crate::gaps::{Gap, Gaps};

/// Where the audio goes.
pub enum Output {
    Device(DeviceInfo),
    /// No sound card: pulled every `period_us` and thrown away. For tests
    /// and for running without an output.
    Null {
        period_us: u32,
    },
}

/// What echo cancellation listens to.
pub enum Speakers {
    Default,
    Off,
    Device(DeviceInfo),
}

pub struct ReceiverConfig {
    pub output: Output,
    pub speakers: Speakers,
    pub small_buffers: bool,
    /// Allow an output that does not look like a virtual cable. Only after a
    /// person said yes: they would hear their own voice.
    pub allow_any_output: bool,
    pub delay: DelayPreset,
    pub effects: mic_dsp::Settings,
}

/// What started, for the person to see.
#[derive(Clone, Debug)]
pub struct Started {
    pub output_name: String,
    pub period_ms: f64,
    pub low_latency: bool,
    /// The speakers echo cancellation listens to, if any.
    pub echo_from: Option<String>,
}

pub fn micros(clock: Instant) -> i64 {
    clock.elapsed().as_micros() as i64
}

/// Latest word from the phone, and the encrypted session.
#[derive(Default)]
pub struct Link {
    /// Status, when it arrived, and the round trip in microseconds.
    pub last: Mutex<Option<(Status, i64, i64)>>,
    /// Replaced on every reconnect.
    pub session: Mutex<Option<mic_link::Session>>,
}

impl Link {
    pub fn new() -> Arc<Link> {
        Arc::new(Link::default())
    }

    pub fn answered(&self, s: Status, at: i64) {
        let trip = i64::from((at as u32).wrapping_sub(s.stamp));
        *self.last.lock().unwrap() = Some((s, at, trip));
    }
}

struct Datagram {
    at: i64,
    len: usize,
    data: [u8; MAX_PACKET],
}

pub struct Receiver {
    stream: Option<Stream>,
    /// What the speakers play, for echo cancellation. Stops when dropped.
    _speakers: Option<Stream>,
    address: SocketAddr,
    stats: Arc<Mutex<Stats>>,
    /// Longest the audio thread spent filling one buffer, in microseconds.
    slowest: Arc<AtomicU64>,
    meter: Arc<Meter>,
    muted: Arc<AtomicBool>,
    /// Loudest sample written since last asked, as `f32` bits.
    out_peak: Arc<AtomicU32>,
    gaps: Arc<Gaps>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Receiver {
    /// Plays whatever audio arrives on `socket`. With a `link`, only packets
    /// that open with its session count, and phone statuses go to it.
    pub fn start(
        cfg: ReceiverConfig,
        socket: UdpSocket,
        clock: Instant,
        link: Option<Arc<Link>>,
    ) -> Result<(Self, Controls, Started)> {
        if let Output::Device(d) = &cfg.output
            && !d.is_virtual
            && !cfg.allow_any_output
        {
            return Err(format!(
                "'{}' looks like real speakers, so you would hear the microphone",
                d.name
            )
            .into());
        }
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        let address = socket.local_addr()?;
        let (queue, packets) = rtrb::RingBuffer::<Datagram>::new(128);
        let stop = Arc::new(AtomicBool::new(false));
        let gaps = Arc::new(Gaps::default());
        let mut threads = vec![];

        let (chain, controls, mut speakers) = mic_dsp::chain(cfg.effects);
        let meter = controls.meter.clone();
        // Echo cancellation listens to the speakers. Never to our own output,
        // which would cancel the voice itself.
        let own = match &cfg.output {
            Output::Device(d) => Some(d.id.clone()),
            Output::Null { .. } => None,
        };
        let heard = match cfg.speakers {
            Speakers::Off => None,
            Speakers::Device(d) => Some(d),
            Speakers::Default => mic_win::default_output().ok(),
        }
        .filter(|s| Some(&s.id) != own.as_ref());
        // Another program may hold the speakers for itself. Better a voice
        // without echo removal than none.
        let (heard, speaker_stream) = match heard {
            None => (None, None),
            Some(s) => match mic_win::record_output(&s.id, move |a| speakers.push(a)) {
                Ok(stream) => (Some(s), Some(stream)),
                Err(e) => {
                    let _ = crate::store::log_connection(&format!(
                        "{}  echo removal is off, cannot listen to {}: {e}",
                        mic_win::local_time(),
                        s.name
                    ));
                    (None, None)
                }
            },
        };
        let decoder = Processed {
            decoder: Decoder::new().map_err(|e| e.message())?,
            chain,
        };
        let fill = Fill {
            packets,
            clock,
            delay: cfg.delay,
            stats: Arc::new(Mutex::new(Stats::default())),
            slowest: Arc::new(AtomicU64::new(0)),
            muted: Arc::new(AtomicBool::new(false)),
            out_peak: Arc::new(AtomicU32::new(0)),
            gaps: gaps.clone(),
        };
        let (stats, slowest, muted, out_peak) = (
            fill.stats.clone(),
            fill.slowest.clone(),
            fill.muted.clone(),
            fill.out_peak.clone(),
        );
        let (stream, started) = match cfg.output {
            Output::Device(d) => {
                let stream = mic_win::play(&d.id, cfg.small_buffers, move |info| {
                    fill.callback(decoder, info.period_us())
                })?;
                let started = Started {
                    output_name: d.name,
                    period_ms: stream.info.period as f64 / 48.0,
                    low_latency: stream.info.low_latency,
                    echo_from: heard.map(|h| h.name),
                };
                (Some(stream), started)
            }
            Output::Null { period_us } => {
                let stop = stop.clone();
                threads.push(std::thread::spawn(move || {
                    let mut pull = fill.callback(decoder, i64::from(period_us));
                    let mut out = vec![0f32; period_us as usize * 48 / 1000];
                    let began = Instant::now();
                    for tick in 1u32.. {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        pull(&mut out);
                        let due =
                            began + Duration::from_micros(u64::from(tick) * u64::from(period_us));
                        std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    }
                }));
                let started = Started {
                    output_name: "no output".into(),
                    period_ms: f64::from(period_us) / 1000.0,
                    low_latency: false,
                    echo_from: heard.map(|h| h.name),
                };
                (None, started)
            }
        };
        // Last, so nothing is left running if the sound could not start.
        threads.push(network(
            socket,
            queue,
            clock,
            link,
            gaps.clone(),
            stop.clone(),
        ));
        let receiver = Self {
            stream,
            _speakers: speaker_stream,
            address,
            stats,
            slowest,
            meter,
            muted,
            out_peak,
            gaps,
            stop,
            threads,
        };
        Ok((receiver, controls, started))
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn stats(&self) -> Stats {
        *self.stats.lock().unwrap()
    }

    pub fn meter(&self) -> Arc<Meter> {
        self.meter.clone()
    }

    /// Mute silences what is played; audio keeps arriving and being decoded,
    /// so unmuting is instant.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    /// Loudest sample played since the last call, after mute.
    pub fn out_peak(&self) -> f32 {
        f32::from_bits(self.out_peak.swap(0, Ordering::Relaxed))
    }

    /// Breaks in the sound since the last call, and what caused them.
    pub fn take_gaps(&self) -> Vec<Gap> {
        self.gaps.take()
    }

    pub fn failure(&self) -> Option<String> {
        self.stream.as_ref().and_then(Stream::failure)
    }

    pub fn slowest_us(&self) -> u64 {
        self.slowest.load(Ordering::Relaxed)
    }

    /// Playout and effect figures, as `mic-cli status` prints them.
    pub fn report(&self, seconds: u64) -> String {
        let s = self.stats();
        let m = self.meter.read();
        let db = |v: f32| 20.0 * v.max(1e-6).log10();
        let echo = if m.echo_cancelled_db.is_finite() {
            format!("{:.0} dB", m.echo_cancelled_db)
        } else {
            "still learning".into()
        };
        format!(
            "{seconds:>5}s  wait {:>5.1} ms (target {:>5.1})  speed {:>+6.0} ppm  received {}  lost {}  repaired {}  late {}  ran dry {}  skipped {}  added {}\n        level in {:.0} dB, out {:.0} dB  automatic gain {:+.1} dB  gate {}  voice {}\n        background {:.0} dB  echo removed {echo}",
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
            db(m.input_peak),
            db(m.output_peak),
            m.auto_gain_db,
            if m.gate_open { "open" } else { "closed" },
            if m.voice { "yes" } else { "no" },
            m.background_db,
        )
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Reads the socket and queues audio for the output thread.
fn network(
    socket: UdpSocket,
    mut queue: rtrb::Producer<Datagram>,
    clock: Instant,
    link: Option<Arc<Link>>,
    gaps: Arc<Gaps>,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        // A game that keeps every core busy must not make packets wait here.
        mic_win::raise_priority();
        let mut data = [0; MAX_PACKET];
        let mut opened = [0; MAX_DATAGRAM];
        while !stop.load(Ordering::Relaxed) {
            // Oversized datagrams come back as errors here and are dropped.
            let Ok((len, _)) = socket.recv_from(&mut data) else {
                continue;
            };
            let at = micros(clock);
            let Some(link) = &link else {
                gaps.arrived(at);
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
                if s.state == mic_net::PhoneState::MicFailed {
                    // Another app has the microphone: not a break in the Wi-Fi.
                    gaps.paused();
                }
                link.answered(s, at);
                continue;
            }
            gaps.arrived(at);
            let _ = queue.push(Datagram {
                at,
                len,
                data: inner,
            });
        }
    })
}

/// Everything the output callback owns or shares.
struct Fill {
    packets: rtrb::Consumer<Datagram>,
    clock: Instant,
    delay: DelayPreset,
    stats: Arc<Mutex<Stats>>,
    slowest: Arc<AtomicU64>,
    muted: Arc<AtomicBool>,
    out_peak: Arc<AtomicU32>,
    gaps: Arc<Gaps>,
}

impl Fill {
    fn callback(mut self, decoder: Processed<Decoder>, period_us: i64) -> impl FnMut(&mut [f32]) {
        let mut playout = Playout::new(decoder, self.delay, period_us);
        move |out: &mut [f32]| {
            let began = micros(self.clock);
            self.gaps.played(began);
            while let Ok(d) = self.packets.pop() {
                if let Ok(p) = AudioPacket::parse(&d.data[..d.len]) {
                    playout.push(&p, d.at);
                }
            }
            playout.pull(out, began);
            if self.muted.load(Ordering::Relaxed) {
                out.fill(0.0);
            }
            let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
            // Non-negative floats order the same as their bits.
            self.out_peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
            // Never wait for the reader: skip this update if it is busy.
            if let Ok(mut s) = self.stats.try_lock() {
                *s = playout.stats();
            }
            self.slowest
                .fetch_max((micros(self.clock) - began) as u64, Ordering::Relaxed);
        }
    }
}
