//! Simulated phone, network and sound card. Time is virtual, so eight hours
//! of streaming takes seconds.

use mic_core::packet::{AudioPacket, Codec, FrameLen, MAX_PACKET, PacketError};
use mic_core::playout::{DelayPreset, FrameDecoder, Playout, Stats};

/// Payload is one f32 level, so tests can see which frame is playing.
struct Level(f32);

impl FrameDecoder for Level {
    fn decode(&mut self, _: Codec, data: &[u8], out: &mut [f32]) -> bool {
        let Ok(b) = data.try_into() else { return false };
        self.0 = f32::from_le_bytes(b);
        out.fill(self.0);
        true
    }
    fn conceal(&mut self, out: &mut [f32]) {
        self.0 *= 0.5;
        out.fill(self.0);
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Net {
    preset: DelayPreset,
    seconds: f64,
    /// Phone clock error in parts per million.
    ppm: f64,
    jitter_us: f64,
    loss: f64,
    repeat: bool,
    /// Network freezes: (start second, length in seconds).
    freeze: Option<(f64, f64)>,
    /// The sound card sometimes takes two buffers at once, then skips a turn.
    greedy_card: bool,
    /// Loudness of each frame by its number.
    level: fn(u32) -> f32,
}

impl Default for Net {
    fn default() -> Self {
        Net {
            preset: DelayPreset::Normal,
            seconds: 60.0,
            ppm: 0.0,
            jitter_us: 0.0,
            loss: 0.0,
            repeat: false,
            freeze: None,
            greedy_card: false,
            level: |_| 0.5,
        }
    }
}

const PERIOD_US: i64 = 10_000;

/// Runs the simulation. Calls `each` once per output period with the time in seconds.
fn run(net: &Net, mut each: impl FnMut(f64, &Stats, &[f32])) -> Stats {
    let mut playout = Playout::new(Level(0.0), net.preset, PERIOD_US);
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut pending: Vec<(i64, u32)> = Vec::new();
    let mut seq = 0u32;
    let mut out = [0f32; 480];
    let mut now = 0i64;
    while (now as f64) < net.seconds * 1e6 {
        // The phone finishes frame `seq` when its own clock says so.
        loop {
            let sent = (f64::from(seq) + 1.0) * 10_000.0 / (1.0 + net.ppm * 1e-6);
            if sent > now as f64 {
                break;
            }
            let mut arrives = sent + 2_000.0 + rng.next() * net.jitter_us;
            if let Some((at, len)) = net.freeze {
                let (from, to) = (at * 1e6, (at + len) * 1e6);
                if arrives >= from && arrives < to {
                    arrives = to + rng.next() * 1_000.0;
                }
            }
            if rng.next() >= net.loss {
                pending.push((arrives as i64, seq));
            }
            seq += 1;
        }
        pending.sort_unstable();
        let due = pending.iter().take_while(|p| p.0 <= now).count();
        for (at, s) in pending.drain(..due) {
            let audio = (net.level)(s).to_le_bytes();
            let before = (net.level)(s.wrapping_sub(1)).to_le_bytes();
            let p = AudioPacket {
                codec: Codec::Opus,
                frame: FrameLen::Ms10,
                seq: s,
                capture_time: s.wrapping_mul(480),
                audio: &audio,
                previous: (net.repeat && s > 0).then_some(&before[..]),
            };
            let mut wire = [0; MAX_PACKET];
            let n = p.write(&mut wire).unwrap();
            playout.push(&AudioPacket::parse(&wire[..n]).unwrap(), at);
        }
        let turn = now / PERIOD_US % 100;
        if !(net.greedy_card && turn == 51) {
            playout.pull(&mut out, now);
            each(now as f64 / 1e6, &playout.stats(), &out);
        }
        if net.greedy_card && turn == 50 {
            playout.pull(&mut out, now);
            each(now as f64 / 1e6, &playout.stats(), &out);
        }
        now += PERIOD_US;
    }
    playout.stats()
}

#[test]
fn perfect_network_plays_everything_with_little_delay() {
    let s = run(&Net::default(), |t, _, out| {
        if t > 0.5 {
            assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-3), "gap at {t}");
        }
    });
    assert_eq!((s.lost, s.late, s.underruns), (0, 0, 0));
    assert!(s.wait_us < 16_000, "waits {} us", s.wait_us);
}

fn eight_hours(ppm: f64) {
    {
        let (mut low, mut high) = (i64::MAX, 0);
        let net = Net {
            seconds: 8.0 * 3600.0,
            ppm,
            jitter_us: 4_000.0,
            ..Net::default()
        };
        let s = run(&net, |t, s, _| {
            if t > 120.0 {
                low = low.min(s.wait_us);
                high = high.max(s.wait_us);
            }
        });
        assert!(high - low < 5_000, "{ppm} ppm: wait moved {low}..{high}");
        assert_eq!((s.underruns, s.lost), (0, 0), "{ppm} ppm: {s:?}");
    }
}

#[test]
fn eight_hours_with_a_slow_phone_clock_never_builds_delay() {
    eight_hours(-100.0);
}

#[test]
fn eight_hours_with_a_fast_phone_clock_never_builds_delay() {
    eight_hours(100.0);
}

#[test]
fn jitter_raises_the_wait_then_plays_cleanly() {
    let net = Net {
        jitter_us: 25_000.0,
        seconds: 120.0,
        ..Net::default()
    };
    let mut settled = None;
    let end = run(&net, |t, s, _| {
        if t > 20.0 && settled.is_none() {
            settled = Some(*s);
        }
    });
    let settled = settled.unwrap();
    assert!(
        end.underruns - settled.underruns <= 1,
        "{settled:?} {end:?}"
    );
    assert!(end.wait_us < 45_000, "{end:?}");
}

#[test]
fn a_frozen_network_does_not_leave_extra_delay() {
    let net = Net {
        seconds: 60.0,
        freeze: Some((20.0, 0.4)),
        ..Net::default()
    };
    let mut before = 0;
    let mut silent_after = 0;
    let end = run(&net, |t, s, out| {
        if t < 20.0 {
            before = s.wait_us;
        }
        if t > 20.6 && out.iter().any(|v| *v < 0.4) {
            silent_after += 1;
        }
    });
    assert_eq!(silent_after, 0, "still broken after the freeze");
    assert!(end.wait_us < before + 3_000, "{before} -> {end:?}");
}

#[test]
fn loss_is_concealed_and_repeats_repair_it() {
    let lossy = Net {
        loss: 0.05,
        ..Net::default()
    };
    let plain = run(&lossy, |_, _, _| {});
    assert!((200..400).contains(&plain.lost), "{plain:?}");

    let repaired = run(
        &Net {
            repeat: true,
            preset: DelayPreset::Stable,
            ..lossy
        },
        |_, _, _| {},
    );
    assert!(repaired.repaired > 200, "{repaired:?}");
    // Only two losses in a row can still be heard: about 0.25 %.
    assert!(repaired.lost < 40, "{repaired:?}");
}

#[test]
fn a_sound_card_that_asks_unevenly_still_gets_steady_audio() {
    let net = Net {
        greedy_card: true,
        ..Net::default()
    };
    let end = run(&net, |t, _, out| {
        if t > 5.0 {
            assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-3), "gap at {t}");
        }
    });
    assert!(end.underruns <= 1, "{end:?}");
    assert!(end.wait_us < 28_000, "{end:?}");
}

#[test]
fn pauses_in_speech_are_used_to_recover_delay() {
    // Speech for 0.8 s, then 0.2 s of quiet.
    let net = Net {
        level: |s| if s % 100 < 80 { 0.5 } else { 0.0 },
        freeze: Some((10.0, 0.05)),
        seconds: 30.0,
        ..Net::default()
    };
    let end = run(&net, |_, _, _| {});
    assert!(end.wait_us < 20_000, "{end:?}");
}

#[test]
fn frame_numbers_wrap_and_senders_restart() {
    let mut p = Playout::new(Level(0.0), DelayPreset::Normal, PERIOD_US);
    let mut out = [0f32; 480];
    let audio = 0.5f32.to_le_bytes();
    let mut now = 0;
    let mut play = |from: u32, count: u32, now: &mut i64| {
        for i in 0..count {
            let packet = AudioPacket {
                codec: Codec::Opus,
                frame: FrameLen::Ms10,
                seq: from.wrapping_add(i),
                capture_time: 0,
                audio: &audio,
                previous: None,
            };
            p.push(&packet, *now);
            p.pull(&mut out, *now);
            *now += PERIOD_US;
        }
        (p.stats(), out[479])
    };
    let (s, level) = play(u32::MAX - 100, 300, &mut now);
    assert_eq!((s.lost, s.underruns), (0, 0));
    assert!((level - 0.5).abs() < 1e-3);
    let (s, level) = play(5, 100, &mut now);
    assert!(s.playing);
    assert!((level - 0.5).abs() < 1e-3);
}

#[test]
fn packets_round_trip() {
    let mut wire = [0; MAX_PACKET];
    for previous in [None, Some(&[9u8, 8][..])] {
        let p = AudioPacket {
            codec: Codec::Opus,
            frame: FrameLen::Ms5,
            seq: u32::MAX,
            capture_time: 77,
            audio: &[1, 2, 3],
            previous,
        };
        let n = p.write(&mut wire).unwrap();
        assert_eq!(AudioPacket::parse(&wire[..n]), Ok(p));
    }
}

#[test]
fn hostile_bytes_never_panic() {
    let mut rng = Rng(99);
    let mut p = Playout::new(Level(0.0), DelayPreset::Normal, PERIOD_US);
    let mut out = [0f32; 480];
    let mut accepted = 0;
    for i in 0..200_000i64 {
        let len = (rng.next() * 64.0) as usize;
        let mut data: Vec<u8> = (0..len).map(|_| (rng.next() * 256.0) as u8).collect();
        // Make most headers valid so the deeper code is reached.
        if len > 3 && rng.next() < 0.8 {
            data[0] = 1;
            data[1] = 0;
            data[2] &= 3;
        }
        if let Ok(packet) = AudioPacket::parse(&data) {
            accepted += 1;
            p.push(&packet, i * 1_000);
        }
        if i % 10 == 0 {
            p.pull(&mut out, i * 1_000);
        }
    }
    assert!(accepted > 50_000, "only {accepted} reached the buffer");
    assert_eq!(
        AudioPacket::parse(&[0; MAX_PACKET + 1]),
        Err(PacketError::TooLong)
    );
}
