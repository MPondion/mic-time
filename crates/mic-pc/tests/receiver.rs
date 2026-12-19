//! The receiver without a sound card: `Output::Null` pulls audio on a timer
//! the way WASAPI would, so playout, effects and mute run for real.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use mic_codec::{Encoder, Quality};
use mic_core::packet::{AudioPacket, FrameLen, MAX_AUDIO, MAX_PACKET};
use mic_core::playout::DelayPreset;
use mic_pc::receiver::{Output, Receiver, ReceiverConfig, Speakers};
use mic_win::DeviceInfo;

fn config(output: Output) -> ReceiverConfig {
    ReceiverConfig {
        output,
        speakers: Speakers::Off,
        small_buffers: true,
        allow_any_output: false,
        delay: DelayPreset::Normal,
        // Raw keeps the tone as sent, so levels are predictable.
        effects: mic_dsp::Preset::Raw.settings(),
    }
}

fn null() -> Output {
    Output::Null { period_us: 10_000 }
}

/// Sends `frames` 10 ms frames of a 440 Hz tone at half scale, in real time.
fn send_tone(to: std::net::SocketAddr, frames: u32) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut encoder = Encoder::new(Quality::Balanced, FrameLen::Ms10).unwrap();
    let n = FrameLen::Ms10.samples();
    let (mut audio, mut wire) = ([0; MAX_AUDIO], [0; MAX_PACKET]);
    let start = Instant::now();
    for seq in 0..frames {
        let pcm: Vec<f32> = (0..n)
            .map(|i| {
                let t = (seq as usize * n + i) as f32 / 48_000.0;
                (t * 440.0 * std::f32::consts::TAU).sin() * 0.5
            })
            .collect();
        let len = encoder.encode(&pcm, &mut audio).unwrap();
        let size = AudioPacket {
            codec: Quality::Balanced.codec(),
            frame: FrameLen::Ms10,
            seq,
            capture_time: seq * n as u32,
            audio: &audio[..len],
            previous: None,
        }
        .write(&mut wire)
        .unwrap();
        socket.send_to(&wire[..size], to).unwrap();
        let due = start + Duration::from_millis(u64::from(seq + 1) * 10);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}

fn start(output: Output) -> Receiver {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (receiver, _controls, _started) =
        Receiver::start(config(output), socket, Instant::now(), None).unwrap();
    receiver
}

#[test]
fn null_output_receives_and_counts_packets() {
    let r = start(null());
    send_tone(r.address(), 100);
    std::thread::sleep(Duration::from_millis(300));
    assert!(r.stats().received >= 95, "received {}", r.stats().received);
    assert!(r.meter().read().input_peak > 0.1);
    assert!(r.out_peak() > 0.1, "the tone reached the output");
    assert_eq!(r.failure(), None);
}

#[test]
fn muted_output_is_silent() {
    let r = start(null());
    r.set_muted(true);
    let to = r.address();
    let sender = std::thread::spawn(move || send_tone(to, 100));
    std::thread::sleep(Duration::from_millis(500));
    r.out_peak(); // drop anything from before mute took hold
    sender.join().unwrap();
    assert_eq!(r.out_peak(), 0.0);
    assert!(r.stats().received >= 95, "audio still arrives while muted");
    r.set_muted(false);
    send_tone(r.address(), 50);
    std::thread::sleep(Duration::from_millis(200));
    assert!(r.out_peak() > 0.1, "unmuting brings the sound back");
}

#[test]
fn real_speakers_need_an_explicit_yes() {
    let speakers = DeviceInfo {
        id: "{0.0.0.00000000}.{speakers}".into(),
        name: "Speakers (Realtek)".into(),
        is_virtual: false,
    };
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let err = Receiver::start(
        config(Output::Device(speakers.clone())),
        socket,
        Instant::now(),
        None,
    )
    .err()
    .expect("refused")
    .to_string();
    assert!(
        err.contains("Speakers (Realtek)") && err.contains("real speakers"),
        "{err}"
    );

    // Allowed, it gets as far as opening the device, which does not exist.
    let mut cfg = config(Output::Device(speakers));
    cfg.allow_any_output = true;
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let err = Receiver::start(cfg, socket, Instant::now(), None)
        .err()
        .expect("no such device")
        .to_string();
    assert!(!err.contains("real speakers"), "{err}");
}
