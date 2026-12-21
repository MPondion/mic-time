//! Tells a break in the sound that came over the network from one this PC
//! caused, so a person knows whether to look at the Wi-Fi or at the PC.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

/// Shorter breaks are covered up and hardly heard.
const HEARD_US: i64 = 60_000;
/// Longer ones are a phone that was stopped or a PC that slept.
const AWAY_US: i64 = 10_000_000;
/// More than this between two looks is not worth keeping.
const KEEP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The phone's packets stopped coming: Wi-Fi, or the phone itself.
    Network,
    /// This PC was too busy to play in time.
    Pc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub cause: Cause,
    pub ms: u32,
}

#[derive(Default)]
pub struct Gaps {
    found: Mutex<Vec<Gap>>,
    /// Only the network thread uses this. Zero before the first packet.
    arrived: AtomicI64,
    /// Only the audio thread uses this. Zero before the first buffer.
    played: AtomicI64,
    /// When the audio thread last came back late, and how late.
    late_at: AtomicI64,
    late_by: AtomicI64,
}

fn heard(gap: i64) -> bool {
    (HEARD_US..AWAY_US).contains(&gap)
}

impl Gaps {
    /// A packet with sound came in. Called by the network thread.
    pub fn arrived(&self, now_us: i64) {
        let last = self.arrived.swap(now_us, Ordering::Relaxed);
        let gap = now_us - last;
        // A PC that stood still also reads its packets late.
        let pc_did_it = self.late_at.load(Ordering::Relaxed) >= last;
        if last == 0 || !heard(gap) || pc_did_it {
            return;
        }
        self.add(Cause::Network, gap);
    }

    /// The phone says it sends nothing for now. Called by the network thread.
    pub fn paused(&self) {
        self.arrived.store(0, Ordering::Relaxed);
    }

    /// The sound card asks for more. Called by the audio thread: never waits.
    pub fn played(&self, now_us: i64) {
        let last = self.played.swap(now_us, Ordering::Relaxed);
        if last != 0 && heard(now_us - last) {
            self.late_at.store(now_us, Ordering::Relaxed);
            self.late_by.fetch_max(now_us - last, Ordering::Relaxed);
        }
    }

    /// What was found since the last call.
    pub fn take(&self) -> Vec<Gap> {
        let late = self.late_by.swap(0, Ordering::Relaxed);
        if late > 0 {
            self.add(Cause::Pc, late);
        }
        std::mem::take(&mut *self.found.lock().unwrap())
    }

    fn add(&self, cause: Cause, us: i64) {
        let mut found = self.found.lock().unwrap();
        if found.len() < KEEP {
            found.push(Gap {
                cause,
                ms: (us / 1_000) as u32,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both sides on time every 10 ms from `from` to `to`, in ms.
    fn steady(g: &Gaps, from: i64, to: i64) {
        for t in (from..=to).step_by(10) {
            g.played(t * 1_000);
            g.arrived(t * 1_000 + 500);
        }
    }

    #[test]
    fn a_silent_network_is_the_networks_fault() {
        let g = Gaps::default();
        steady(&g, 10, 1_000);
        for t in (1_010..1_400).step_by(10) {
            g.played(t * 1_000);
        }
        steady(&g, 1_400, 2_000);
        let want = Gap {
            cause: Cause::Network,
            ms: 400,
        };
        assert_eq!(g.take(), [want]);
        assert_eq!(g.take(), []);
    }

    #[test]
    fn a_pc_that_stood_still_is_not_blamed_on_the_network() {
        let g = Gaps::default();
        steady(&g, 10, 1_000);
        steady(&g, 1_200, 2_000);
        let want = Gap {
            cause: Cause::Pc,
            ms: 200,
        };
        assert_eq!(g.take(), [want]);
    }

    #[test]
    fn small_jitter_and_long_absences_are_not_reported() {
        let g = Gaps::default();
        steady(&g, 10, 1_000);
        steady(&g, 1_040, 2_000);
        steady(&g, 60_000, 61_000);
        assert_eq!(g.take(), []);
        g.paused();
        for t in (61_010..63_000).step_by(10) {
            g.played(t * 1_000);
        }
        steady(&g, 63_000, 64_000);
        assert_eq!(g.take(), []);
    }
}
