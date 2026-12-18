//! Platform-neutral audio transport logic. No I/O, no clocks, no threads:
//! callers pass time in, which keeps everything here testable by simulation.

#![forbid(unsafe_code)]

pub mod packet;
pub mod playout;
pub mod resample;

/// Every stage between capture and the output device runs at this rate, in mono.
pub const SAMPLE_RATE: u32 = 48_000;

/// Longest frame we ever send (10 ms).
pub const MAX_FRAME_SAMPLES: usize = 480;
