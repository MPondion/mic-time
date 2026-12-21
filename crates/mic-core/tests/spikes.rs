//! How late the voice really is while the Wi-Fi misbehaves. Each frame's
//! loudness is its number, so what plays tells when it was spoken.

use mic_core::packet::{AudioPacket, Codec, FrameLen, MAX_PACKET};
use mic_core::playout::{DelayPreset, FrameDecoder, Playout};

const FRAME_US: i64 = 10_000;

struct Number(f32);
impl FrameDecoder for Number {
    fn decode(&mut self, _: Codec, data: &[u8], out: &mut [f32]) -> bool {
        self.0 = f32::from_le_bytes(data.try_into().unwrap());
        out.fill(self.0);
        true
    }
    fn conceal(&mut self, out: &mut [f32]) {
        out.fill(self.0);
    }
}

/// Plays 40 s where `net` says how long frame `n` travels, in microseconds.
/// Returns, for each 10 ms, how old the newest playing frame is in ms.
fn ages(net: impl Fn(i64) -> i64) -> Vec<(f64, f64, bool)> {
    let mut p = Playout::new(Number(0.0), DelayPreset::Normal, FRAME_US);
    let mut packets: Vec<(i64, u32)> = (0..4_000)
        .map(|n| ((n + 1) * FRAME_US + net(n), n as u32))
        .collect();
    packets.sort_unstable();
    let mut next = 0;
    let mut out = [0f32; 480];
    let mut ages = vec![];
    for tick in 1..4_000 {
        let now = tick * FRAME_US;
        while next < packets.len() && packets[next].0 <= now {
            let (at, n) = packets[next];
            next += 1;
            let audio = (n as f32).to_le_bytes();
            let packet = AudioPacket {
                codec: Codec::Opus,
                frame: FrameLen::Ms10,
                seq: n,
                capture_time: 0,
                audio: &audio,
                previous: None,
            };
            let mut wire = [0; MAX_PACKET];
            let len = packet.write(&mut wire).unwrap();
            p.push(&AudioPacket::parse(&wire[..len]).unwrap(), at);
        }
        p.pull(&mut out, now);
        let age = (now - (f64::from(out[479]) as i64 + 1) * FRAME_US) as f64 / 1e3;
        ages.push((now as f64 / 1e6, age, p.stats().playing));
    }
    ages
}

/// Oldest voice heard between two moments, in ms. Panics if nothing played.
fn oldest(a: &[(f64, f64, bool)], from: f64, to: f64) -> f64 {
    let heard = a.iter().filter(|x| x.0 >= from && x.0 < to);
    assert!(
        heard.clone().all(|x| x.2),
        "silent between {from} and {to} s"
    );
    heard.map(|x| x.1).fold(0.0, f64::max)
}

const BASE: i64 = 2_000;

/// Nothing arrives for `ms` from second 20, then everything at once.
fn burst(ms: i64) -> impl Fn(i64) -> i64 {
    move |n| {
        let since = (n + 1) * FRAME_US - 20_000_000;
        let left = ms * 1_000 - since;
        BASE + if since >= 0 && left > 0 { left } else { 0 }
    }
}

/// The same stall, but the backlog drains at only 1.5 times real time.
fn drain(ms: i64) -> impl Fn(i64) -> i64 {
    move |n| {
        let since = (n + 1) * FRAME_US - 20_000_000;
        BASE + if since < 0 {
            0
        } else {
            (ms * 1_000 - since / 3).max(0)
        }
    }
}

#[test]
fn a_stall_that_ends_in_a_burst_leaves_no_lag() {
    for ms in [40, 80, 150, 300, 600] {
        let a = ages(burst(ms));
        let end = 20.0 + ms as f64 / 1e3;
        assert!(oldest(&a, end + 0.1, 39.0) <= 90.0, "{ms} ms");
    }
}

#[test]
fn a_backlog_that_comes_in_slowly_is_caught_up_as_it_arrives() {
    for ms in [150, 300, 600] {
        let a = ages(drain(ms));
        // The Wi-Fi itself is late until here; no player can beat that.
        let caught_up = 20.0 + 3.0 * ms as f64 / 1e3;
        let late = oldest(&a, caught_up + 0.05, 39.0);
        assert!(late <= 110.0, "{ms} ms stall: {late} ms late afterwards");
    }
}

#[test]
fn a_link_that_was_slow_for_a_second_leaves_no_lag() {
    let a = ages(|n| {
        if (2_000..2_100).contains(&n) {
            100_000
        } else {
            BASE
        }
    });
    assert!(oldest(&a, 21.3, 39.0) <= 110.0);
}
