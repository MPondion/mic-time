//! Second-order filters, from Robert Bristow-Johnson's Audio EQ Cookbook.

use std::f64::consts::TAU;

const RATE: f64 = 48_000.0;

/// Coefficients `b0 b1 b2 a1 a2`, already divided by `a0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coefficients([f64; 5]);

/// Transposed direct form II. State in f64, so low frequencies stay clean.
#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    c: Coefficients,
    s: [f64; 2],
}

impl Biquad {
    pub fn set(&mut self, c: Coefficients) {
        self.c = c;
    }

    pub fn run(&mut self, x: f32) -> f32 {
        let [b0, b1, b2, a1, a2] = self.c.0;
        let x = f64::from(x);
        let y = b0 * x + self.s[0];
        self.s[0] = b1 * x - a1 * y + self.s[1];
        self.s[1] = b2 * x - a2 * y;
        y as f32
    }

    fn make(b: [f64; 3], a: [f64; 3]) -> Coefficients {
        Coefficients([
            b[0] / a[0],
            b[1] / a[0],
            b[2] / a[0],
            a[1] / a[0],
            a[2] / a[0],
        ])
    }

    fn angle(hz: f32) -> (f64, f64) {
        let w = TAU * f64::from(hz) / RATE;
        (w.cos(), w.sin())
    }

    pub fn high_pass(hz: f32, q: f64) -> Coefficients {
        let (cos, sin) = Self::angle(hz);
        let alpha = sin / (2.0 * q);
        Self::make(
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
            [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
        )
    }

    pub fn peak(hz: f32, gain_db: f32, q: f64) -> Coefficients {
        let a = 10f64.powf(f64::from(gain_db) / 40.0);
        let (cos, sin) = Self::angle(hz);
        let alpha = sin / (2.0 * q);
        Self::make(
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        )
    }

    fn shelf(hz: f32, gain_db: f32, high: bool) -> Coefficients {
        let a = 10f64.powf(f64::from(gain_db) / 40.0);
        let (cos, sin) = Self::angle(hz);
        // Shelf slope 1.
        let alpha = sin / 2.0 * 2f64.sqrt();
        let root = 2.0 * a.sqrt() * alpha;
        let s = if high { -1.0 } else { 1.0 };
        let (ap, am) = (a + 1.0, a - 1.0);
        Self::make(
            [
                a * (ap - s * am * cos + root),
                s * 2.0 * a * (am - s * ap * cos),
                a * (ap - s * am * cos - root),
            ],
            [
                ap + s * am * cos + root,
                -s * 2.0 * (am + s * ap * cos),
                ap + s * am * cos - root,
            ],
        )
    }

    pub fn low_shelf(hz: f32, gain_db: f32) -> Coefficients {
        Self::shelf(hz, gain_db, false)
    }

    pub fn high_shelf(hz: f32, gain_db: f32) -> Coefficients {
        Self::shelf(hz, gain_db, true)
    }
}
