//! Turns irregular packets into a steady sample stream.
//!
//! One object does three jobs that depend on each other: ordering packets,
//! choosing how long to wait for late ones, and matching the phone's clock to
//! the PC's. Nothing here allocates after construction, so it may run on the
//! audio output thread.
//!
//! The central number is the *wait*: how long the fastest packets sit in the
//! buffer before they play. It must cover the spread between the fastest and
//! slowest packets plus one output period. Waiting longer only adds delay.

use crate::packet::{AudioPacket, Codec, FrameLen, MAX_AUDIO};
use crate::resample::Resampler;
use crate::{MAX_FRAME_SAMPLES, SAMPLE_RATE};

const SLOTS: usize = 64;
/// Allowance for uneven wake-ups of the output thread.
const SAFETY_US: i64 = 2_000;
/// 0.2 % (about 3 cents), too small to hear as a change of pitch.
const MAX_CORRECTION: f64 = 0.002;
/// Speed change for each microsecond of error (200 ppm per millisecond).
const GAIN: f64 = 200e-6 / 1_000.0;
/// Give up and wait for a fresh start after this much concealed audio.
const MAX_STALL_US: i64 = 60_000;
/// Sound this much older than needed is dropped, even in mid-word: a short jump
/// is easier to talk over than seconds of lag after the Wi-Fi hiccuped.
const TOO_OLD_US: f64 = 20_000.0;
/// Most frames dropped while filling one buffer. Each still runs through the
/// decoder and effects, which must not make the sound card wait.
const MAX_SKIPS: u32 = 8;
const QUIET: f32 = 0.004;
const BLEND: usize = 96;

/// Turns packet bytes into samples. Must not allocate.
pub trait FrameDecoder {
    /// Fills `out`, or returns false if the data is unusable.
    fn decode(&mut self, codec: Codec, data: &[u8], out: &mut [f32]) -> bool;
    /// Fills `out` with a plausible continuation of the last audio.
    fn conceal(&mut self, out: &mut [f32]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayPreset {
    LowLatency,
    Normal,
    Stable,
}

impl DelayPreset {
    /// Shortest and longest wait, in microseconds.
    const fn range(self) -> (i64, i64) {
        match self {
            DelayPreset::LowLatency => (5_000, 30_000),
            DelayPreset::Normal => (10_000, 60_000),
            DelayPreset::Stable => (40_000, 150_000),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub received: u64,
    /// Frames that never arrived and were concealed.
    pub lost: u64,
    /// Frames that arrived after their turn.
    pub late: u64,
    /// Frames rescued by the copy in the next packet.
    pub repaired: u64,
    /// Times the buffer ran dry.
    pub underruns: u64,
    /// Frames removed to shorten the delay.
    pub skipped: u64,
    /// Frames added to lengthen the delay.
    pub inserted: u64,
    pub wait_us: i64,
    pub target_us: i64,
    pub correction_ppm: f64,
    pub playing: bool,
    /// Highest sample since the last `take_peak`.
    pub peak: f32,
}

#[derive(Clone)]
struct Slot {
    seq: i64,
    codec: Codec,
    copy: bool,
    len: u16,
    data: [u8; MAX_AUDIO],
}

const EMPTY: i64 = i64::MIN;

/// Fastest and slowest packet delay over the last eight seconds.
struct Spread {
    buckets: [(i64, i64); 8],
    second: i64,
}

impl Spread {
    const NONE: (i64, i64) = (i64::MAX, i64::MIN);

    fn new() -> Self {
        Self {
            buckets: [Self::NONE; 8],
            second: 0,
        }
    }

    fn add(&mut self, now_us: i64, delay: i64) {
        let second = now_us.div_euclid(1_000_000);
        if second > self.second {
            for s in (self.second + 1..=second).rev().take(8) {
                self.buckets[s.rem_euclid(8) as usize] = Self::NONE;
            }
            self.second = second;
        }
        let b = &mut self.buckets[second.rem_euclid(8) as usize];
        *b = (b.0.min(delay), b.1.max(delay));
    }

    fn range(&self) -> Option<(i64, i64)> {
        let r = self
            .buckets
            .iter()
            .fold(Self::NONE, |a, b| (a.0.min(b.0), a.1.max(b.1)));
        (r.0 <= r.1).then_some(r)
    }
}

pub struct Playout<D> {
    decoder: D,
    preset: DelayPreset,
    period_us: i64,
    frame: FrameLen,
    slots: Box<[Slot]>,
    /// Newest frame number seen, extended so it never wraps.
    newest: Option<i64>,
    next: i64,
    playing: bool,
    stalled: i64,
    spread: Spread,
    /// How far ahead of real time the device has asked, to catch uneven cards.
    demand: Spread,
    asked_us: f64,
    /// When the next sample we hand out will reach the device.
    next_out_us: f64,
    wait: Option<f64>,
    target: f64,
    resampler: Resampler,
    scratch: [f32; MAX_FRAME_SAMPLES],
    last_sample: f32,
    blend: bool,
    /// Dropping a backlog. Goes on until the delay is right again.
    catching_up: bool,
    stats: Stats,
}

impl<D: FrameDecoder> Playout<D> {
    /// `period_us` is how much audio the output device asks for at a time.
    pub fn new(decoder: D, preset: DelayPreset, period_us: i64) -> Self {
        let empty = Slot {
            seq: EMPTY,
            codec: Codec::Opus,
            copy: false,
            len: 0,
            data: [0; MAX_AUDIO],
        };
        Self {
            decoder,
            preset,
            period_us,
            frame: FrameLen::Ms10,
            slots: vec![empty; SLOTS].into_boxed_slice(),
            newest: None,
            next: 0,
            playing: false,
            stalled: 0,
            spread: Spread::new(),
            demand: Spread::new(),
            asked_us: 0.0,
            next_out_us: 0.0,
            wait: None,
            target: preset.range().0 as f64,
            resampler: Resampler::new(),
            scratch: [0.0; MAX_FRAME_SAMPLES],
            last_sample: 0.0,
            blend: false,
            catching_up: false,
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            wait_us: self.wait.unwrap_or(0.0) as i64,
            target_us: self.target as i64,
            correction_ppm: (self.step() - 1.0) * 1e6,
            playing: self.playing,
            ..self.stats
        }
    }

    pub fn take_peak(&mut self) -> f32 {
        std::mem::take(&mut self.stats.peak)
    }

    /// Adds a packet that reached this machine at `arrival_us`.
    pub fn push(&mut self, p: &AudioPacket<'_>, arrival_us: i64) {
        if p.audio.len() > MAX_AUDIO || p.previous.is_some_and(|d| d.len() > MAX_AUDIO) {
            return;
        }
        let mut seq = match self.newest {
            Some(n) => n + i64::from(p.seq.wrapping_sub(n as u32) as i32),
            None => i64::from(p.seq),
        };
        // A changed format or a big jump means the sender started over.
        let far = self
            .newest
            .is_some_and(|n| (seq - n).abs() >= SLOTS as i64 - 1);
        if far || (p.frame != self.frame && self.newest.is_some()) {
            self.restart();
            seq = i64::from(p.seq);
        }
        self.frame = p.frame;
        self.newest = Some(self.newest.map_or(seq, |n| n.max(seq)));
        self.stats.received += 1;

        let frame_us = self.frame.micros();
        let delay = arrival_us - seq * frame_us;
        self.spread.add(arrival_us, delay);
        self.update_target();

        if self.playing {
            let queued = self.resampler.queued() as i64 * 1_000_000 / i64::from(SAMPLE_RATE);
            let plays_at = self.next_out_us + ((seq - self.next) * frame_us + queued) as f64;
            let fastest = self.spread.range().map_or(delay, |r| r.0);
            let wait = plays_at - arrival_us as f64 + (delay - fastest) as f64;
            let w = self.wait.get_or_insert(wait);
            *w += (wait - *w) * frame_us as f64 / 1e6;
        }

        if self.playing && seq < self.next {
            self.stats.late += 1;
            return;
        }
        self.store(seq, p.codec, p.audio, false);
        if let Some(prev) = p.previous
            && (!self.playing || seq > self.next)
        {
            self.store(seq - 1, p.codec, prev, true);
        }
    }

    /// Fills `out` with audio for the device. `now_us` uses the same clock as `push`.
    pub fn pull(&mut self, out: &mut [f32], now_us: i64) {
        let predicted = self.next_out_us;
        let error = now_us as f64 - predicted;
        self.next_out_us = if error.abs() > 50_000.0 {
            // First call, or the PC was asleep.
            self.demand = Spread::new();
            now_us as f64
        } else {
            predicted + error * 0.05
        };
        self.asked_us += out.len() as f64 * 1e6 / f64::from(SAMPLE_RATE);
        self.demand.add(now_us, self.asked_us as i64 - now_us);

        if !self.playing && !self.try_start(now_us) {
            self.ramp_to_silence(out);
        } else {
            let mut done = 0;
            while done < out.len() {
                if !self.resampler.can_pull() {
                    self.next_frame();
                    if !self.playing {
                        break;
                    }
                    continue;
                }
                out[done] = self.resampler.pull(self.step());
                done += 1;
            }
            if done > 0 {
                self.last_sample = out[done - 1];
            }
            self.ramp_to_silence(&mut out[done..]);
        }
        let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
        self.stats.peak = self.stats.peak.max(peak);
        self.next_out_us += out.len() as f64 * 1e6 / f64::from(SAMPLE_RATE);
    }

    fn step(&self) -> f64 {
        let error = self.wait.map_or(0.0, |w| w - self.target);
        1.0 + (error * GAIN).clamp(-MAX_CORRECTION, MAX_CORRECTION)
    }

    fn update_target(&mut self) {
        let Some((fast, slow)) = self.spread.range() else {
            return;
        };
        let (min, max) = self.preset.range();
        let uneven = self.demand.range().map_or(0, |(low, high)| high - low);
        let floor = self.period_us + uneven + SAFETY_US;
        let want = (slow - fast + floor).clamp(min, max.max(floor)) as f64;
        // Grow at once. The eight-second window already remembers trouble, so
        // once it has passed, shrink by four milliseconds a second.
        let decay = self.frame.micros() as f64 / 250.0;
        self.target = want.max(self.target - decay);
    }

    fn slot(&self, seq: i64) -> usize {
        seq.rem_euclid(SLOTS as i64) as usize
    }

    fn has(&self, seq: i64) -> bool {
        self.slots[self.slot(seq)].seq == seq
    }

    fn store(&mut self, seq: i64, codec: Codec, data: &[u8], copy: bool) {
        let i = self.slot(seq);
        let s = &mut self.slots[i];
        // Keep what we have, except that an original replaces a copy.
        if s.seq > seq || (s.seq == seq && (copy || !s.copy)) {
            return;
        }
        s.seq = seq;
        s.codec = codec;
        s.copy = copy;
        s.len = data.len() as u16;
        s.data[..data.len()].copy_from_slice(data);
    }

    fn restart(&mut self) {
        for s in &mut self.slots {
            s.seq = EMPTY;
        }
        self.newest = None;
        self.stop();
    }

    fn stop(&mut self) {
        self.playing = false;
        self.catching_up = false;
        self.stalled = 0;
        self.wait = None;
        self.spread = Spread::new();
    }

    /// Starts at the frame whose wait would equal the target. After a network
    /// stall this drops the old backlog instead of playing it late.
    fn try_start(&mut self, now_us: i64) -> bool {
        let (Some(newest), Some((fastest, _))) = (self.newest, self.spread.range()) else {
            return false;
        };
        let frame_us = self.frame.micros();
        let start = (now_us - fastest - self.target as i64).div_euclid(frame_us);
        if start > newest || !(start - SLOTS as i64..=start).any(|s| self.has(s)) {
            return false;
        }
        let Some(first) = (start..=newest).find(|s| self.has(*s)) else {
            return false;
        };
        if first != start {
            return false;
        }
        self.next = start;
        self.playing = true;
        self.resampler.reset();
        self.blend = true;
        true
    }

    /// Decodes or invents one frame and queues it.
    fn next_frame(&mut self) {
        let n = self.frame.samples();
        let frame_us = self.frame.micros() as f64;
        let mut skips = 0;
        loop {
            let i = self.slot(self.next);
            if self.slots[i].seq == self.next {
                let s = &self.slots[i];
                let usable =
                    self.decoder
                        .decode(s.codec, &s.data[..s.len as usize], &mut self.scratch[..n]);
                if !usable {
                    self.stats.lost += 1;
                    self.decoder.conceal(&mut self.scratch[..n]);
                } else if s.copy {
                    self.stats.repaired += 1;
                }
                self.slots[i].seq = EMPTY;
                self.next += 1;
                self.stalled = 0;

                let error = self.wait.map_or(0.0, |w| w - self.target);
                let quiet = self.scratch[..n].iter().all(|s| s.abs() < QUIET);
                // Counted from what is waiting right now. The averaged wait
                // takes seconds to notice a backlog arriving.
                let waiting = self.newest.map_or(0, |n| n - self.next) as f64 * frame_us;
                let spare = if self.catching_up {
                    frame_us
                } else {
                    TOO_OLD_US
                };
                self.catching_up = waiting > self.target + spare;
                let too_long = self.catching_up;
                if (too_long || (quiet && error > frame_us))
                    && skips < MAX_SKIPS
                    && self.has(self.next)
                {
                    skips += 1;
                    self.shift_wait(-frame_us);
                    self.stats.skipped += 1;
                    self.blend = true;
                    continue;
                }
                self.queue(n);
                // Never add sound while plenty is waiting to be played.
                if quiet && error < -frame_us && waiting < self.target {
                    self.shift_wait(frame_us);
                    self.stats.inserted += 1;
                    self.queue(n);
                }
                return;
            }
            if self.newest.is_some_and(|newest| newest > self.next) {
                self.next += 1;
                if self.stalled > 0 {
                    // Its time was already filled while we waited for it.
                    self.stalled -= 1;
                    self.shift_wait(-frame_us);
                    self.stats.lost += 1;
                    continue;
                }
                self.stats.lost += 1;
                self.decoder.conceal(&mut self.scratch[..n]);
                self.queue(n);
                return;
            }
            // Nothing left to play: cover the gap, and hold our place.
            if self.stalled == 0 {
                self.stats.underruns += 1;
            }
            self.stalled += 1;
            if self.stalled * self.frame.micros() > MAX_STALL_US {
                self.stop();
                return;
            }
            self.shift_wait(frame_us);
            self.decoder.conceal(&mut self.scratch[..n]);
            self.queue(n);
            return;
        }
    }

    fn shift_wait(&mut self, by: f64) {
        if let Some(w) = &mut self.wait {
            *w += by;
        }
    }

    fn queue(&mut self, n: usize) {
        if self.blend {
            let from = self.last_sample;
            for (i, s) in self.scratch[..BLEND.min(n)].iter_mut().enumerate() {
                let t = i as f32 / BLEND as f32;
                *s = *s * t + from * (1.0 - t);
            }
            self.blend = false;
        }
        self.last_sample = self.scratch[n - 1];
        self.resampler.push(&self.scratch[..n]);
    }

    fn ramp_to_silence(&mut self, out: &mut [f32]) {
        for s in out {
            self.last_sample *= 0.97;
            if self.last_sample.abs() < 1e-5 {
                self.last_sample = 0.0;
            }
            *s = self.last_sample;
        }
    }
}
