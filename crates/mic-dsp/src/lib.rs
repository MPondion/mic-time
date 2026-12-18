//! The sound chain on the PC: high-pass, echo cancellation, steady-noise removal,
//! noise suppression, gate, EQ, gain, automatic level and limiter. Every setting can change while audio plays.
//!
//! Runs on the audio thread: after setup it never allocates, locks or waits.

#![forbid(unsafe_code)]

mod filter;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use filter::Biquad;
use mic_core::packet::Codec;
use mic_core::playout::FrameDecoder;
use nnnoiseless::DenoiseState;
use sonora::config::{EchoCanceller, NoiseSuppression, NoiseSuppressionLevel};
use sonora::{AudioProcessing, Config, StreamConfig};

const RATE: f32 = 48_000.0;
/// Noise suppression works on blocks of this many samples (10 ms).
pub const BLOCK: usize = nnnoiseless::FRAME_SIZE;
/// Delay the noise suppressor adds by itself: one block.
pub const NOISE_DELAY: usize = BLOCK;
/// The EQ's centre frequencies.
pub const EQ_HZ: [f32; 5] = [100.0, 300.0, 1_000.0, 3_000.0, 8_000.0];
/// How many seconds of sound the background is learned from.
const FLOOR_SECONDS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    /// Sound quieter than this is turned down, in dB below full scale.
    pub threshold_db: f32,
    /// How long it stays open after you stop talking.
    pub release_ms: f32,
    /// How far it turns sound down when closed, in dB.
    pub range_db: f32,
}

/// Removal of steady background noise such as hiss and fans. It keeps
/// learning the room while you are quiet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Steady {
    Off,
    Low,
    Moderate,
    High,
    VeryHigh,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Skip every effect except the limiter, to compare.
    pub bypass: bool,
    /// Removes rumble below this frequency. `None` is off.
    pub high_pass_hz: Option<f32>,
    /// Removes what the PC's speakers play from the microphone sound.
    pub echo: bool,
    pub steady: Steady,
    /// Noise suppression strength, 0 to 1. Zero switches it off, and its delay with it.
    /// Strong on hum, fans and rumble; weak on even, hissy noise.
    pub noise: f32,
    pub gate: Option<Gate>,
    /// Gain of each EQ band in dB, at the frequencies in [`EQ_HZ`].
    pub eq_db: [f32; 5],
    pub gain_db: f32,
    /// Slowly brings speech to a steady loudness. Adjusts only while a voice is heard.
    pub auto_level: bool,
    /// Loudest possible output, in dB below full scale.
    pub ceiling_db: f32,
}

impl Default for Settings {
    /// Starting values, to be tuned by listening.
    fn default() -> Self {
        Self {
            bypass: false,
            high_pass_hz: Some(80.0),
            echo: true,
            steady: Steady::Moderate,
            noise: 0.8,
            gate: None,
            eq_db: [0.0; 5],
            gain_db: 0.0,
            auto_level: true,
            ceiling_db: -1.0,
        }
    }
}

/// Starting points people pick by what they are doing. Every value can still
/// be changed afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// WhatsApp, Discord and the like: the defaults.
    Calls,
    /// Louder rooms, keyboards and fans: stronger cleaning and a gate.
    Gaming,
    /// Natural sound for recording: light cleaning, steady level left alone.
    Recording,
    /// No processing except the ceiling.
    Raw,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Calls,
        Preset::Gaming,
        Preset::Recording,
        Preset::Raw,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Calls => "calls",
            Preset::Gaming => "gaming",
            Preset::Recording => "recording",
            Preset::Raw => "raw",
        }
    }

    pub fn from_name(name: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn settings(self) -> Settings {
        let calls = Settings::default();
        match self {
            Preset::Calls => calls,
            Preset::Gaming => Settings {
                steady: Steady::High,
                noise: 1.0,
                gate: Some(Gate {
                    threshold_db: -50.0,
                    release_ms: 200.0,
                    range_db: 30.0,
                }),
                ..calls
            },
            Preset::Recording => Settings {
                high_pass_hz: Some(60.0),
                steady: Steady::Low,
                noise: 0.4,
                auto_level: false,
                ..calls
            },
            Preset::Raw => Settings {
                bypass: true,
                ..calls
            },
        }
    }
}

impl Settings {
    /// Brings every value into its safe range.
    pub fn clamped(mut self) -> Self {
        let fix = |v: f32, low: f32, high: f32, default: f32| {
            if v.is_finite() {
                v.clamp(low, high)
            } else {
                default
            }
        };
        self.high_pass_hz = self.high_pass_hz.map(|f| fix(f, 20.0, 300.0, 80.0));
        self.noise = fix(self.noise, 0.0, 1.0, 0.0);
        self.gate = self.gate.map(|g| Gate {
            threshold_db: fix(g.threshold_db, -80.0, 0.0, -50.0),
            release_ms: fix(g.release_ms, 20.0, 2_000.0, 200.0),
            range_db: fix(g.range_db, 0.0, 80.0, 30.0),
        });
        for e in &mut self.eq_db {
            *e = fix(*e, -15.0, 15.0, 0.0);
        }
        self.gain_db = fix(self.gain_db, -30.0, 30.0, 0.0);
        self.ceiling_db = fix(self.ceiling_db, -20.0, 0.0, -1.0);
        self
    }
}

/// What a level meter shows. Updated by the audio thread.
#[derive(Default)]
pub struct Meter {
    input: AtomicU32,
    output: AtomicU32,
    gate_open: AtomicBool,
    auto_gain: AtomicU32,
    voice: AtomicBool,
    background: AtomicU32,
    echo_cancelled: AtomicU32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// Loudest sample since the last reading, before and after the effects.
    pub input_peak: f32,
    pub output_peak: f32,
    pub gate_open: bool,
    /// Gain the automatic level is applying now, in dB.
    pub auto_gain_db: f32,
    /// A voice was heard in the last block.
    pub voice: bool,
    /// Learned loudness of the room while you are quiet, in dB.
    pub background_db: f32,
    /// How much echo is being removed, in dB. Not a number until it knows.
    pub echo_cancelled_db: f32,
}

impl Meter {
    pub fn read(&self) -> Reading {
        let take = |a: &AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        Reading {
            input_peak: take(&self.input),
            output_peak: take(&self.output),
            gate_open: self.gate_open.load(Ordering::Relaxed),
            auto_gain_db: f32::from_bits(self.auto_gain.load(Ordering::Relaxed)),
            voice: self.voice.load(Ordering::Relaxed),
            background_db: f32::from_bits(self.background.load(Ordering::Relaxed)),
            echo_cancelled_db: f32::from_bits(self.echo_cancelled.load(Ordering::Relaxed)),
        }
    }
}

/// Held by the interface. Hands settings to the chain without waiting.
pub struct Controls {
    send: rtrb::Producer<Settings>,
    pub meter: Arc<Meter>,
}

impl Controls {
    /// Returns false if the chain has not caught up with earlier changes yet.
    pub fn set(&mut self, settings: Settings) -> bool {
        self.send.push(settings.clamped()).is_ok()
    }
}

/// Hands the chain what the speakers play. Never waits; drops sound if the
/// chain falls behind.
pub struct Speakers {
    send: rtrb::Producer<f32>,
}

impl Speakers {
    pub fn push(&mut self, audio: &[f32]) {
        let n = audio.len().min(self.send.slots());
        if let Ok(mut chunk) = self.send.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let split = a.len();
            a.copy_from_slice(&audio[..split]);
            b.copy_from_slice(&audio[split..n]);
            chunk.commit_all();
        }
    }
}

pub struct Chain {
    settings: Settings,
    /// False until the filters have been set up once.
    ready: bool,
    receive: rtrb::Consumer<Settings>,
    meter: Arc<Meter>,
    high_pass: [Biquad; 2],
    eq: [Biquad; 5],
    blocks: Blocks,
    /// Counts down while a voice was heard recently, in samples.
    voice_hold: u32,
    gate_level: f32,
    gate_gain: f32,
    gate_hold: u32,
    level: f32,
    auto_db: f32,
    limiter: f32,
}

pub fn chain(settings: Settings) -> (Chain, Controls, Speakers) {
    let (send, receive) = rtrb::RingBuffer::new(16);
    let (speaker_send, speaker_receive) = rtrb::RingBuffer::new(24_000);
    let meter = Arc::new(Meter::default());
    let mut c = Chain {
        settings: Settings::default(),
        ready: false,
        receive,
        meter: meter.clone(),
        high_pass: [Biquad::default(); 2],
        eq: [Biquad::default(); 5],
        blocks: Blocks::new(speaker_receive),
        voice_hold: 0,
        gate_level: 0.0,
        gate_gain: 1.0,
        gate_hold: 0,
        level: 0.0,
        auto_db: 0.0,
        limiter: 1.0,
    };
    c.apply(settings.clamped());
    let speakers = Speakers { send: speaker_send };
    (c, Controls { send, meter }, speakers)
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// Per-sample smoothing factor for a time constant in milliseconds.
fn smoothing(ms: f32) -> f32 {
    1.0 - (-1_000.0 / (ms * RATE)).exp()
}

impl Chain {
    fn apply(&mut self, s: Settings) {
        let old = self.settings;
        let all = !std::mem::replace(&mut self.ready, true);
        if (all || s.high_pass_hz != old.high_pass_hz)
            && let Some(f) = s.high_pass_hz
        {
            // Two stages with these Qs make a 4th-order Butterworth.
            let q = [0.541_196, 1.306_563];
            for (b, q) in self.high_pass.iter_mut().zip(q) {
                b.set(Biquad::high_pass(f, q));
            }
        }
        if all || s.eq_db != old.eq_db {
            let last = EQ_HZ.len() - 1;
            for (i, b) in self.eq.iter_mut().enumerate() {
                let (f, g) = (EQ_HZ[i], s.eq_db[i]);
                b.set(match i {
                    0 => Biquad::low_shelf(f, g),
                    i if i == last => Biquad::high_shelf(f, g),
                    _ => Biquad::peak(f, g, 1.0),
                });
            }
        }
        self.settings = s;
    }

    /// Delay the chain adds now, for a frame of `frame` samples.
    pub fn delay(&self, frame: usize) -> usize {
        let s = &self.settings;
        let mut d = 0;
        if self.uses_blocks() {
            d += (BLOCK - frame % BLOCK) % BLOCK;
        }
        if !s.bypass && s.noise > 0.0 {
            d += NOISE_DELAY;
        }
        d
    }

    fn uses_blocks(&self) -> bool {
        let s = &self.settings;
        !s.bypass && (s.noise > 0.0 || s.echo || s.steady != Steady::Off || s.auto_level)
    }

    /// Processes audio in place. Any length works; 10 ms frames add the least delay.
    pub fn process(&mut self, audio: &mut [f32]) {
        let mut latest = None;
        while let Ok(s) = self.receive.pop() {
            latest = Some(s);
        }
        if let Some(s) = latest {
            self.apply(s);
        }
        let mut peak = 0f32;
        for x in audio.iter_mut() {
            // Damaged input must never poison the filters.
            // Real audio stays near ±1; the noise library panics on huge values.
            *x = if x.is_finite() {
                x.clamp(-4.0, 4.0)
            } else {
                0.0
            };
            peak = peak.max(x.abs());
        }
        self.meter
            .input
            .fetch_max(peak.to_bits(), Ordering::Relaxed);

        let s = self.settings;
        if !s.bypass {
            if s.high_pass_hz.is_some() {
                for x in audio.iter_mut() {
                    let first = self.high_pass[0].run(*x);
                    *x = self.high_pass[1].run(first);
                }
            }
            if self.uses_blocks() {
                self.blocks.setup(s.echo, s.steady);
                self.blocks.run(audio, s.noise);
                if self.blocks.speaking {
                    self.voice_hold = (0.3 * RATE) as u32;
                }
                let m = &self.meter;
                m.voice.store(self.blocks.speaking, Ordering::Relaxed);
                m.background
                    .store(self.blocks.floor_db.to_bits(), Ordering::Relaxed);
                let echo = self.blocks.echo_cancelled_db().unwrap_or(f32::NAN);
                m.echo_cancelled.store(echo.to_bits(), Ordering::Relaxed);
            } else {
                // Keep the speaker sound from piling up while unused.
                let waiting = self.blocks.speakers.slots();
                if let Ok(c) = self.blocks.speakers.read_chunk(waiting) {
                    c.commit_all();
                }
            }
            if let Some(g) = s.gate {
                self.gate(audio, g);
            } else {
                self.meter.gate_open.store(true, Ordering::Relaxed);
            }
            if s.eq_db.iter().any(|g| *g != 0.0) {
                for x in audio.iter_mut() {
                    *x = self.eq.iter_mut().fold(*x, |v, b| b.run(v));
                }
            }
            let gain = db(s.gain_db);
            if s.auto_level {
                self.auto_level(audio, gain);
            } else {
                for x in audio.iter_mut() {
                    *x *= gain;
                }
            }
        }
        self.limit(audio, db(s.ceiling_db));
    }

    fn gate(&mut self, audio: &mut [f32], g: Gate) {
        let (follow, attack) = (smoothing(5.0), smoothing(2.0));
        let release = smoothing(g.release_ms * 0.3);
        let threshold = db(g.threshold_db);
        let closed = db(-g.range_db);
        let hold = (0.05 * RATE) as u32;
        for x in audio.iter_mut() {
            self.gate_level += (x.abs() - self.gate_level) * follow;
            if self.gate_level > threshold {
                self.gate_hold = hold;
            } else {
                self.gate_hold = self.gate_hold.saturating_sub(1);
            }
            let (target, speed) = if self.gate_hold > 0 {
                (1.0, attack)
            } else {
                (closed, release)
            };
            self.gate_gain += (target - self.gate_gain) * speed;
            *x *= self.gate_gain;
        }
        let open = self.gate_hold > 0;
        self.meter.gate_open.store(open, Ordering::Relaxed);
    }

    fn auto_level(&mut self, audio: &mut [f32], gain: f32) {
        const TARGET_DB: f32 = -20.0;
        const MAX_BOOST_DB: f32 = 24.0;
        let follow = smoothing(300.0);
        // dB per sample: slow up, quicker down.
        let (up, down) = (3.0 / RATE, 10.0 / RATE);
        for x in audio.iter_mut() {
            let v = *x * gain;
            self.level += (v * v - self.level) * follow;
            let rms = self.level.sqrt();
            // Only learn from a voice: echo, room and silence must not be boosted.
            self.voice_hold = self.voice_hold.saturating_sub(1);
            if self.voice_hold > 0 && rms > 1e-5 {
                let want = (TARGET_DB - 20.0 * rms.log10()).clamp(-MAX_BOOST_DB, MAX_BOOST_DB);
                let step = (want - self.auto_db).clamp(-down, up);
                self.auto_db += step;
            }
            *x = v * db(self.auto_db);
        }
        let bits = self.auto_db.to_bits();
        self.meter.auto_gain.store(bits, Ordering::Relaxed);
    }

    /// Never lets a sample past the ceiling. Recovers over about 50 ms.
    fn limit(&mut self, audio: &mut [f32], ceiling: f32) {
        let release = smoothing(50.0);
        let mut peak = 0f32;
        for x in audio.iter_mut() {
            let need = if x.abs() > ceiling {
                ceiling / x.abs()
            } else {
                1.0
            };
            self.limiter = if need < self.limiter {
                need
            } else {
                self.limiter + (1.0 - self.limiter) * release
            };
            *x = (*x * self.limiter).clamp(-ceiling, ceiling);
            peak = peak.max(x.abs());
        }
        self.meter
            .output
            .fetch_max(peak.to_bits(), Ordering::Relaxed);
    }
}

/// Work done in 10 ms blocks: echo cancellation, steady-noise removal,
/// RNNoise and voice detection. Fed in blocks whatever the frame size.
struct Blocks {
    apm: AudioProcessing,
    /// What the echo and steady-noise stages are set to now.
    apm_setup: (bool, Steady),
    rnn: Box<DenoiseState<'static>>,
    block: [f32; BLOCK],
    filled: usize,
    /// The sound before RNNoise, delayed as much as RNNoise delays its own.
    delay: [f32; NOISE_DELAY],
    at: usize,
    /// Processed and unprocessed sound waiting to go out, side by side.
    ready: VecDeque<(f32, f32)>,
    started: bool,
    /// What the speakers played, to cancel as echo.
    speakers: rtrb::Consumer<f32>,
    /// Chance that the last block held a voice, 0 to 1.
    voice: f32,
    /// A voice clearly louder than the background was in the last block.
    speaking: bool,
    /// Learned loudness of the background, in dB. NaN until first heard.
    floor_db: f32,
    /// Quietest block of each of the last few seconds, in dB, newest at `second`.
    quietest: [f32; FLOOR_SECONDS],
    /// Loudest block of each of those seconds, in dB.
    loudest: [f32; FLOOR_SECONDS],
    second: usize,
    blocks_this_second: u32,
}

fn apm_config(echo: bool, steady: Steady) -> Config {
    let level = match steady {
        Steady::Off => None,
        Steady::Low => Some(NoiseSuppressionLevel::Low),
        Steady::Moderate => Some(NoiseSuppressionLevel::Moderate),
        Steady::High => Some(NoiseSuppressionLevel::High),
        Steady::VeryHigh => Some(NoiseSuppressionLevel::VeryHigh),
    };
    Config {
        echo_canceller: echo.then(EchoCanceller::default),
        noise_suppression: level.map(|level| NoiseSuppression {
            level,
            ..Default::default()
        }),
        ..Default::default()
    }
}

impl Blocks {
    fn new(speakers: rtrb::Consumer<f32>) -> Self {
        let mono = StreamConfig::new(48_000, 1);
        Self {
            apm: AudioProcessing::builder()
                .config(apm_config(false, Steady::Off))
                .capture_config(mono)
                .render_config(mono)
                .build(),
            apm_setup: (false, Steady::Off),
            rnn: DenoiseState::new(),
            block: [0.0; BLOCK],
            filled: 0,
            delay: [0.0; NOISE_DELAY],
            at: 0,
            ready: VecDeque::with_capacity(4 * BLOCK),
            started: false,
            speakers,
            voice: 0.0,
            speaking: false,
            floor_db: f32::NAN,
            quietest: [f32::INFINITY; FLOOR_SECONDS],
            loudest: [f32::NEG_INFINITY; FLOOR_SECONDS],
            second: 0,
            blocks_this_second: 0,
        }
    }

    /// Changing these rebuilds parts of the canceller, so only on a real change.
    fn setup(&mut self, echo: bool, steady: Steady) {
        if self.apm_setup != (echo, steady) {
            self.apm_setup = (echo, steady);
            self.apm.apply_config(apm_config(echo, steady));
        }
    }

    fn run(&mut self, audio: &mut [f32], strength: f32) {
        // Longer pieces would make the queue grow, which allocates.
        for piece in audio.chunks_mut(BLOCK) {
            self.run_piece(piece, strength);
        }
    }

    fn run_piece(&mut self, audio: &mut [f32], strength: f32) {
        if !self.started {
            // Frames that divide 10 ms evenly then complete a block exactly.
            let wait = (BLOCK - audio.len() % BLOCK) % BLOCK;
            self.ready.extend(std::iter::repeat_n((0.0, 0.0), wait));
            self.started = true;
        }
        for x in audio.iter() {
            self.block[self.filled] = *x;
            self.filled += 1;
            if self.filled == BLOCK {
                self.filled = 0;
                self.finish_block(strength);
            }
        }
        let keep = 1.0 - strength;
        for x in audio.iter_mut() {
            let (wet, dry) = self.ready.pop_front().unwrap_or_default();
            *x = if strength > 0.0 {
                wet * strength + dry * keep
            } else {
                dry
            };
        }
    }

    fn finish_block(&mut self, strength: f32) {
        // RNNoise expects 16-bit sample values.
        const SCALE: f32 = 32_768.0;
        let (echo, steady) = self.apm_setup;
        if echo {
            // Hand over all speaker sound that has arrived, so the canceller
            // hears it before its echo reaches the microphone. It finds the
            // delay itself. A huge backlog means it was switched off: skip it.
            if self.speakers.slots() > 50 * BLOCK {
                let old = self.speakers.slots() - BLOCK;
                if let Ok(c) = self.speakers.read_chunk(old) {
                    c.commit_all();
                }
            }
            let mut unused = [0f32; BLOCK];
            while let Ok(c) = self.speakers.read_chunk(BLOCK) {
                let mut speaker = [0f32; BLOCK];
                let (a, b) = c.as_slices();
                speaker[..a.len()].copy_from_slice(a);
                speaker[a.len()..].copy_from_slice(b);
                c.commit_all();
                let _ = self.apm.process_render_f32(&[&speaker], &mut [&mut unused]);
            }
        }
        if echo || steady != Steady::Off {
            let input = self.block;
            if self
                .apm
                .process_capture_f32(&[&input], &mut [&mut self.block])
                .is_err()
            {
                self.block = input;
            }
        }
        let input = self.block.map(|v| v * SCALE);
        let mut wet = [0.0; BLOCK];
        self.voice = self.rnn.process_frame(&mut wet, &input);
        self.learn_background();
        for (w, v) in wet.iter().zip(self.block) {
            let delayed = std::mem::replace(&mut self.delay[self.at], v);
            self.at = (self.at + 1) % NOISE_DELAY;
            // Without RNNoise in use, the sound goes out undelayed.
            let dry = if strength > 0.0 { delayed } else { v };
            self.ready.push_back((w / SCALE, dry));
        }
    }

    /// The background is the quietest moment of the last few seconds: people
    /// pause between words, so this needs no guess about who is talking, and a
    /// louder room is learned within FLOOR_SECONDS. Speech is then a voice
    /// clearly above it.
    fn learn_background(&mut self) {
        let rms = (self.block.iter().map(|v| v * v).sum::<f32>() / BLOCK as f32).sqrt();
        let level = 20.0 * rms.max(1e-7).log10();
        // Digital silence (start-up, mute, a lost link) is not a room.
        if level < -100.0 {
            self.speaking = false;
            return;
        }
        let now = self.second;
        self.quietest[now] = self.quietest[now].min(level);
        self.loudest[now] = self.loudest[now].max(level);
        self.blocks_this_second += 1;
        if self.blocks_this_second == 100 {
            self.blocks_this_second = 0;
            self.second = (self.second + 1) % FLOOR_SECONDS;
            self.quietest[self.second] = f32::INFINITY;
            self.loudest[self.second] = f32::NEG_INFINITY;
        }
        // The quietest 10 ms of steady noise sits about 2 dB below its average.
        let floor = self.quietest.iter().fold(f32::INFINITY, |a, b| a.min(*b)) + 2.0;
        self.floor_db = if self.floor_db.is_nan() {
            floor
        } else {
            self.floor_db + (floor - self.floor_db) * 0.02
        };
        // Speech rises and falls between syllables; a fan or hiss stays even,
        // even when the voice detector is fooled by it.
        let before = (now + FLOOR_SECONDS - 1) % FLOOR_SECONDS;
        let swing = self.loudest[now].max(self.loudest[before])
            - self.quietest[now].min(self.quietest[before]);
        self.speaking = self.voice > 0.6 && level > self.floor_db + 6.0 && swing > 12.0;
    }

    fn echo_cancelled_db(&self) -> Option<f32> {
        let stats = self.apm.statistics();
        stats.echo_return_loss_enhancement.map(|v| v as f32)
    }
}

/// Decodes, then runs the chain on every frame, including concealed ones.
pub struct Processed<D> {
    pub decoder: D,
    pub chain: Chain,
}

impl<D: FrameDecoder> FrameDecoder for Processed<D> {
    fn decode(&mut self, codec: Codec, data: &[u8], out: &mut [f32]) -> bool {
        let ok = self.decoder.decode(codec, data, out);
        if ok {
            self.chain.process(out);
        }
        ok
    }

    fn conceal(&mut self, out: &mut [f32]) {
        self.decoder.conceal(out);
        self.chain.process(out);
    }
}
