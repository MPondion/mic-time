//! Windowed-sinc resampler for tiny, continuously changing speed corrections.
//! Pull-based: push whole frames in, take any number of samples out.

use crate::MAX_FRAME_SAMPLES;

const TAPS: usize = 32;
const PHASES: usize = 256;
const CAPACITY: usize = MAX_FRAME_SAMPLES * 4;

pub struct Resampler {
    /// `PHASES + 1` rows so the last phase can interpolate towards the next.
    table: Box<[[f32; TAPS]]>,
    buf: Box<[f32; CAPACITY]>,
    len: usize,
    pos: usize,
    frac: f64,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    pub fn new() -> Self {
        let table = (0..=PHASES)
            .map(|p| {
                let shift = p as f64 / PHASES as f64;
                let mut row = [0f32; TAPS];
                let mut sum = 0.0;
                let raw: [f64; TAPS] = std::array::from_fn(|t| {
                    let x = t as f64 - (TAPS / 2 - 1) as f64 - shift;
                    let v = sinc(x) * kaiser(x / (TAPS / 2) as f64);
                    sum += v;
                    v
                });
                for (r, v) in row.iter_mut().zip(raw) {
                    *r = (v / sum) as f32;
                }
                row
            })
            .collect();
        let mut s = Self {
            table,
            buf: Box::new([0.0; CAPACITY]),
            len: 0,
            pos: 0,
            frac: 0.0,
        };
        s.reset();
        s
    }

    /// Forgets queued audio and starts from silence.
    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.len = TAPS / 2 - 1;
        self.pos = 0;
        self.frac = 0.0;
    }

    /// Input samples not yet played.
    pub fn queued(&self) -> usize {
        self.len.saturating_sub(self.pos + TAPS / 2 - 1)
    }

    pub fn can_pull(&self) -> bool {
        self.pos + TAPS < self.len
    }

    pub fn push(&mut self, samples: &[f32]) {
        if self.len + samples.len() > CAPACITY {
            self.buf.copy_within(self.pos..self.len, 0);
            self.len -= self.pos;
            self.pos = 0;
        }
        let n = samples.len().min(CAPACITY - self.len);
        debug_assert_eq!(n, samples.len(), "resampler overfilled");
        self.buf[self.len..self.len + n].copy_from_slice(&samples[..n]);
        self.len += n;
    }

    /// Produces one sample and advances by `step` input samples (about 1.0).
    /// Call only when `can_pull` is true.
    pub fn pull(&mut self, step: f64) -> f32 {
        let window = &self.buf[self.pos..self.pos + TAPS];
        let p = self.frac * PHASES as f64;
        let row = p as usize;
        let blend = (p - row as f64) as f32;
        let (a, b) = (&self.table[row], &self.table[row + 1]);
        let mut out = 0.0;
        for i in 0..TAPS {
            out += window[i] * (a[i] + (b[i] - a[i]) * blend);
        }
        self.frac += step;
        let whole = self.frac as usize;
        self.pos += whole;
        self.frac -= whole as f64;
        out
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let a = std::f64::consts::PI * x;
        a.sin() / a
    }
}

fn kaiser(x: f64) -> f64 {
    const BETA: f64 = 8.0;
    if x.abs() >= 1.0 {
        return 0.0;
    }
    bessel(BETA * (1.0 - x * x).sqrt()) / bessel(BETA)
}

fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (x / 2.0 / k as f64).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(step: f64, freq: f64, outputs: usize) -> Vec<f32> {
        let mut r = Resampler::new();
        let mut n = 0usize;
        (0..outputs)
            .map(|_| {
                while !r.can_pull() {
                    let f: Vec<f32> = (n..n + 480)
                        .map(|i| (i as f64 * freq * std::f64::consts::TAU / 48_000.0).sin() as f32)
                        .collect();
                    n += 480;
                    r.push(&f);
                }
                r.pull(step)
            })
            .collect()
    }

    #[test]
    fn unity_speed_is_transparent() {
        for (i, s) in run(1.0, 1_000.0, 5_000).iter().enumerate() {
            let want = (i as f64 * 1_000.0 * std::f64::consts::TAU / 48_000.0).sin() as f32;
            assert!((s - want).abs() < 1e-5, "sample {i}: {s} vs {want}");
        }
    }

    #[test]
    fn small_corrections_stay_clean_up_to_high_voice_frequencies() {
        for freq in [200.0, 1_000.0, 8_000.0, 15_000.0] {
            let step = 1.0007;
            let mut worst = 0f64;
            for (i, s) in run(step, freq, 48_000).iter().enumerate().skip(100) {
                let want = (i as f64 * step * freq * std::f64::consts::TAU / 48_000.0).sin();
                worst = worst.max((*s as f64 - want).abs());
            }
            assert!(worst < 0.002, "{freq} Hz error {worst}");
        }
    }
}
