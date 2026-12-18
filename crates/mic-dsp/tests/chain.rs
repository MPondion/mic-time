//! Each effect, checked by measurement.

use std::time::Instant;

use mic_dsp::{BLOCK, EQ_HZ, Gate, NOISE_DELAY, Settings, Steady, chain};

const RATE: f32 = 48_000.0;

fn off() -> Settings {
    Settings {
        bypass: false,
        high_pass_hz: None,
        echo: false,
        steady: Steady::Off,
        noise: 0.0,
        gate: None,
        eq_db: [0.0; 5],
        gain_db: 0.0,
        auto_level: false,
        ceiling_db: 0.0,
    }
}

fn sine(hz: f32, level: f32, seconds: f32) -> Vec<f32> {
    (0..(seconds * RATE) as usize)
        .map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * level)
        .collect()
}

/// Repeatable white noise.
fn noise(level: f32, seconds: f32) -> Vec<f32> {
    let mut x = 12_345u32;
    (0..(seconds * RATE) as usize)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
        })
        .collect()
}

/// Pink noise, closer to fans and rooms than white noise. Paul Kellet's filter.
fn pink(level: f32, seconds: f32) -> Vec<f32> {
    let mut b = [0f32; 3];
    noise(1.0, seconds)
        .into_iter()
        .map(|w| {
            b[0] = 0.99765 * b[0] + w * 0.099_046;
            b[1] = 0.963 * b[1] + w * 0.296_516_4;
            b[2] = 0.57 * b[2] + w * 1.052_691_3;
            (b[0] + b[1] + b[2] + w * 0.1848) * level * 0.25
        })
        .collect()
}

/// A rough vowel: a 140 Hz buzz with falling harmonics, switched on and off like syllables.
fn speech(level: f32, seconds: f32) -> Vec<f32> {
    (0..(seconds * RATE) as usize)
        .map(|i| {
            let t = i as f32 / RATE;
            let on = if (t * 3.0).fract() < 0.6 { 1.0 } else { 0.0 };
            let buzz: f32 = (1..30)
                .map(|h| (t * 140.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32)
                .sum();
            buzz * level * on * 0.4
        })
        .collect()
}

fn run(settings: Settings, input: &[f32], frame: usize) -> Vec<f32> {
    let (mut c, _, _) = chain(settings);
    let mut out = input.to_vec();
    for f in out.chunks_mut(frame) {
        c.process(f);
    }
    out
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.log10()
}

/// Level change of a tone through the chain, measured after it settles.
fn tone_gain_db(settings: Settings, hz: f32) -> f32 {
    let input = sine(hz, 0.1, 1.0);
    let out = run(settings, &input, 480);
    db(rms(&out[24_000..]) / rms(&input[24_000..]))
}

#[test]
fn with_everything_off_sound_passes_untouched() {
    let input = speech(0.3, 1.0);
    assert_eq!(run(off(), &input, 480), input);
    let bypass = Settings {
        bypass: true,
        ceiling_db: 0.0,
        ..Settings::default()
    };
    assert_eq!(run(bypass, &input, 480), input);
}

#[test]
fn high_pass_removes_rumble_and_keeps_voice() {
    let s = Settings {
        high_pass_hz: Some(80.0),
        ..off()
    };
    assert!(tone_gain_db(s, 20.0) < -40.0);
    assert!(tone_gain_db(s, 50.0) < -15.0);
    assert!(tone_gain_db(s, 300.0).abs() < 0.3);
    assert!(tone_gain_db(s, 3_000.0).abs() < 0.1);
}

#[test]
fn every_eq_band_lands_where_it_should() {
    for (band, hz) in EQ_HZ.iter().enumerate() {
        for gain in [-9.0, 6.0] {
            let mut s = off();
            s.eq_db[band] = gain;
            let got = tone_gain_db(s, *hz);
            // Shelves reach half their gain at the corner frequency.
            let want = if band == 0 || band == 4 {
                gain / 2.0
            } else {
                gain
            };
            assert!(
                (got - want).abs() < 0.5,
                "band {band} {gain} dB: got {got:.2}"
            );
            if band == 2 {
                assert!(tone_gain_db(s, 8_000.0).abs() < 1.0, "1 kHz band leaks");
            }
        }
    }
}

#[test]
fn noise_suppression_removes_background_but_keeps_speech() {
    let s = Settings {
        noise: 1.0,
        ..off()
    };
    let hiss = pink(0.02, 3.0);
    let out = run(s, &hiss, 480);
    let cut = db(rms(&out[48_000..]) / rms(&hiss[48_000..]));
    // Measured 12 dB on pink noise, 60 dB on rumble, only 2 dB on white hiss.
    assert!(cut < -10.0, "background only reduced {cut:.1} dB");

    let voice = speech(0.3, 3.0);
    let mixed: Vec<f32> = voice.iter().zip(&hiss).map(|(v, n)| v + n).collect();
    let out = run(s, &mixed, 480);
    let kept = db(rms(&out[48_000..]) / rms(&voice[48_000..]));
    assert!(kept > -6.0, "speech dropped {kept:.1} dB");
}

#[test]
fn half_strength_removes_less() {
    let hiss = pink(0.02, 3.0);
    let level = |noise| {
        let out = run(Settings { noise, ..off() }, &hiss, 480);
        db(rms(&out[48_000..]) / rms(&hiss[48_000..]))
    };
    let (full, half) = (level(1.0), level(0.5));
    assert!(half > full + 6.0, "full {full:.1} dB, half {half:.1} dB");
    assert!(half < -3.0, "half {half:.1} dB");
}

/// Finds how far `out` lags `input`.
fn lag(input: &[f32], out: &[f32]) -> usize {
    (0..2_000)
        .max_by(|a, b| {
            let score = |d: &usize| {
                input[20_000..60_000]
                    .iter()
                    .zip(&out[20_000 + d..])
                    .map(|(x, y)| x * y)
                    .sum::<f32>()
            };
            score(a).total_cmp(&score(b))
        })
        .unwrap()
}

#[test]
fn noise_suppression_adds_exactly_the_delay_it_reports() {
    let voice = speech(0.3, 2.0);
    for frame in [480, 240] {
        for strength in [1.0, 0.3] {
            let s = Settings {
                noise: strength,
                ..off()
            };
            let (c, _, _) = chain(s);
            let out = run(s, &voice, frame);
            // The processed sound itself may shift a sample; the unprocessed part may not.
            let slack = if strength > 0.5 { 2 } else { 0 };
            let found = lag(&voice, &out);
            assert!(
                found.abs_diff(c.delay(frame)) <= slack,
                "frame {frame}: {found}"
            );
        }
    }
    let (c, _, _) = chain(Settings {
        noise: 1.0,
        ..off()
    });
    assert_eq!(c.delay(480), NOISE_DELAY);
    assert_eq!(c.delay(240), NOISE_DELAY + BLOCK / 2);
    assert_eq!(chain(off()).0.delay(480), 0);
}

#[test]
fn the_gate_closes_on_background_and_opens_for_speech() {
    let s = Settings {
        gate: Some(Gate {
            threshold_db: -40.0,
            release_ms: 200.0,
            range_db: 30.0,
        }),
        ..off()
    };
    let quiet = noise(0.003, 1.0);
    let out = run(s, &quiet, 480);
    let cut = db(rms(&out[24_000..]) / rms(&quiet[24_000..]));
    assert!((cut + 30.0).abs() < 1.0, "closed gate cut {cut:.1} dB");
    let loud = sine(300.0, 0.3, 1.0);
    let out = run(s, &loud, 480);
    assert!(db(rms(&out[24_000..]) / rms(&loud[24_000..])).abs() < 0.1);
}

#[test]
fn the_limiter_never_lets_a_peak_through() {
    let s = Settings {
        gain_db: 30.0,
        ceiling_db: -1.0,
        ..off()
    };
    let out = run(s, &speech(0.5, 2.0), 480);
    let ceiling = 10f32.powf(-1.0 / 20.0);
    assert!(out.iter().all(|v| v.abs() <= ceiling + 1e-6));
    assert!(rms(&out) > 0.2, "limiter crushed the sound");
}

#[test]
fn automatic_level_lifts_quiet_speech_and_leaves_silence_alone() {
    let s = Settings {
        auto_level: true,
        ..off()
    };
    // About -40 dBFS while talking: needs about 20 dB. A real microphone
    // always hears a faint room between words, here about -70 dBFS.
    let room = pink(0.001, 12.0);
    let quiet: Vec<f32> = speech(0.03, 12.0)
        .iter()
        .zip(&room)
        .map(|(v, r)| v + r)
        .collect();
    let out = run(s, &quiet, 480);
    let level = db(rms(&out[8 * 48_000..]));
    assert!((level + 20.0).abs() < 4.0, "settled at {level:.1} dBFS");

    let silence = noise(0.0005, 5.0);
    let out = run(s, &silence, 480);
    assert!(
        db(rms(&out) / rms(&silence)).abs() < 0.1,
        "boosted the background"
    );
}

#[test]
fn settings_change_while_playing_and_bad_values_are_tamed() {
    let (mut c, mut controls, _) = chain(off());
    let mut audio = sine(1_000.0, 0.1, 0.5);
    let mut loud = Settings {
        gain_db: 1e9,
        eq_db: [f32::NAN; 5],
        ..off()
    };
    loud.high_pass_hz = Some(-5.0);
    assert!(controls.set(loud));
    for f in audio.chunks_mut(480) {
        c.process(f);
    }
    assert!(audio.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
    // +30 dB is the most gain allowed: 0.1 becomes about 3, then limited to 1.
    assert!(rms(&audio[12_000..]) > 0.5);
    let reading = controls.meter.read();
    assert!(reading.output_peak <= 1.0 && reading.input_peak > 0.09);
}

#[test]
fn damaged_input_never_breaks_the_chain() {
    let (mut c, _, _) = chain(Settings::default());
    let mut bad = [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30, -1e30].repeat(96);
    c.process(&mut bad);
    let mut after = sine(440.0, 0.3, 0.2);
    for f in after.chunks_mut(480) {
        c.process(f);
    }
    assert!(
        bad.iter()
            .chain(&after)
            .all(|v| v.is_finite() && v.abs() <= 1.0)
    );
}

#[test]
fn the_whole_chain_is_cheap() {
    let s = Settings {
        gate: Some(Gate {
            threshold_db: -50.0,
            release_ms: 200.0,
            range_db: 20.0,
        }),
        eq_db: [2.0, -1.0, 1.0, 3.0, 2.0],
        ..Settings::default()
    };
    let (mut c, _, _) = chain(s);
    let mut audio = speech(0.3, 10.0);
    let start = Instant::now();
    for f in audio.chunks_mut(480) {
        c.process(f);
    }
    let per_frame = start.elapsed().as_secs_f64() * 1e6 / 1_000.0;
    // Each 10 ms frame must take a small fraction of 10 ms.
    assert!(per_frame < 1_000.0, "{per_frame:.0} us per frame");
    println!("{per_frame:.0} us per 10 ms frame");
}

/// Plays `far` from the speakers while the microphone picks up `near` plus
/// an echo of `far`: quieter, 40 ms late and slightly muffled, like a room.
fn with_echo(near: &[f32], far: &[f32], echo_settings: Settings) -> Vec<f32> {
    with_echo_arriving(near, far, echo_settings, 480, 1_920)
}

/// As above, with the speaker sound handed over in pieces of `burst`
/// samples, ahead of the microphone, as Windows delivers it.
fn with_echo_arriving(
    near: &[f32],
    far: &[f32],
    echo_settings: Settings,
    burst: usize,
    late: usize,
) -> Vec<f32> {
    let (mut c, _, mut speakers) = chain(echo_settings);
    let mut muffle = 0f32;
    let heard: Vec<f32> = (0..near.len())
        .map(|i| {
            let e = if i >= late { far[i - late] } else { 0.0 };
            muffle += (e - muffle) * 0.5;
            near[i] + muffle * 0.4
        })
        .collect();
    let mut out = heard.clone();
    let mut given = 0;
    for (n, f) in out.chunks_mut(480).enumerate() {
        while given < (n + 1) * 480 && given < far.len() {
            let end = (given + burst).min(far.len());
            speakers.push(&far[given..end]);
            given = end;
        }
        c.process(f);
    }
    out
}

#[test]
fn echo_cancellation_copes_with_speaker_sound_in_bursts() {
    let far = speech(0.3, 8.0);
    let silence = vec![0.0; far.len()];
    let on = Settings {
        echo: true,
        ..off()
    };
    let out = with_echo_arriving(&silence, &far, on, 1_440, 1_920);
    let left = db(rms(&out[5 * 48_000..]) / rms(&far[5 * 48_000..]));
    assert!(left < -28.0, "echo only down to {left:.1} dB");
}

#[test]
fn echo_cancellation_removes_what_the_speakers_play() {
    let far = speech(0.3, 8.0);
    let silence = vec![0.0; far.len()];
    let on = Settings {
        echo: true,
        ..off()
    };
    let out = with_echo(&silence, &far, on);
    let left = db(rms(&out[5 * 48_000..]) / rms(&far[5 * 48_000..]));
    let without = with_echo(&silence, &far, off());
    let before = db(rms(&without[5 * 48_000..]) / rms(&far[5 * 48_000..]));
    println!("echo {before:.1} dB before, {left:.1} dB after");
    assert!(
        left < before - 20.0,
        "echo only down to {left:.1} dB from {before:.1}"
    );
}

#[test]
fn echo_cancellation_keeps_your_own_voice() {
    let near = speech(0.3, 6.0);
    let silence = vec![0.0; near.len()];
    let out = with_echo(
        &near,
        &silence,
        Settings {
            echo: true,
            ..off()
        },
    );
    let kept = db(rms(&out[3 * 48_000..]) / rms(&near[3 * 48_000..]));
    println!("voice kept at {kept:.1} dB");
    assert!(kept > -3.0, "voice dropped {kept:.1} dB");
}

#[test]
fn steady_noise_removal_takes_out_hiss() {
    let hiss = noise(0.01, 4.0);
    let out = run(
        Settings {
            steady: Steady::High,
            ..off()
        },
        &hiss,
        480,
    );
    let cut = db(rms(&out[2 * 48_000..]) / rms(&hiss[2 * 48_000..]));
    println!("white hiss reduced {cut:.1} dB");
    assert!(cut < -10.0, "hiss only reduced {cut:.1} dB");
}

#[test]
fn the_background_is_learned_and_followed() {
    let (mut c, controls, _) = chain(Settings {
        auto_level: true,
        ..off()
    });
    let mut feed = |level: f32, seconds: f32| {
        let mut room = pink(level, seconds);
        for f in room.chunks_mut(480) {
            c.process(f);
        }
        (db(rms(&room)), controls.meter.read().background_db)
    };
    let quiet = db(rms(&pink(0.01, 3.0)));
    let (_, learned) = feed(0.01, 3.0);
    assert!(
        (learned - quiet).abs() < 4.0,
        "room {quiet:.1} dB, learned {learned:.1}"
    );
    // A room 12 dB louder is learned within a few seconds.
    let (_, later) = feed(0.04, 6.0);
    assert!(
        (later - (quiet + 12.0)).abs() < 4.0,
        "{learned:.1} then {later:.1}"
    );
}

#[test]
fn automatic_level_ignores_loud_noise_that_is_not_a_voice() {
    // Includes a fan switching on partway: louder, but still not a voice.
    let s = Settings {
        auto_level: true,
        ..off()
    };
    let mut room = pink(0.003, 3.0);
    room.extend(pink(0.02, 8.0));
    let out = run(s, &room, 480);
    let change = db(rms(&out[9 * 48_000..]) / rms(&room[9 * 48_000..]));
    assert!(change.abs() < 2.0, "boosted noise by {change:.1} dB");
}

#[test]
fn echo_cancellation_reaches_bluetooth_speaker_delays() {
    // Bluetooth speakers can add a quarter of a second or more.
    let far = speech(0.3, 8.0);
    let silence = vec![0.0; far.len()];
    let on = Settings {
        echo: true,
        ..off()
    };
    let out = with_echo_arriving(&silence, &far, on, 480, 19_200);
    let left = db(rms(&out[5 * 48_000..]) / rms(&far[5 * 48_000..]));
    assert!(left < -28.0, "echo 400 ms late only down to {left:.1} dB");
}

#[test]
fn silence_is_not_learned_as_the_room() {
    let (mut c, controls, _) = chain(Settings {
        auto_level: true,
        ..off()
    });
    let mut audio = vec![0.0; 48_000];
    audio.extend(pink(0.01, 3.0));
    for f in audio.chunks_mut(480) {
        c.process(f);
    }
    let room = db(rms(&pink(0.01, 3.0)));
    let learned = controls.meter.read().background_db;
    assert!(
        (learned - room).abs() < 4.0,
        "room {room:.1}, learned {learned:.1}"
    );
}

#[test]
fn presets_have_names_and_differ_where_they_should() {
    use mic_dsp::Preset;
    for p in Preset::ALL {
        assert_eq!(Preset::from_name(p.name()), Some(p));
        assert_eq!(
            p.settings(),
            p.settings().clamped(),
            "{p:?} is out of range"
        );
    }
    assert_eq!(Preset::from_name("loud"), None);
    assert_eq!(Preset::Calls.settings(), Settings::default());
    let gaming = Preset::Gaming.settings();
    assert!(gaming.gate.is_some() && gaming.noise > Settings::default().noise);
    let recording = Preset::Recording.settings();
    assert!(!recording.auto_level && recording.noise < Settings::default().noise);
    // Every preset keeps echo removal, because it is what speakers need most.
    assert!(Preset::ALL.iter().all(|p| p.settings().echo));
    assert!(Preset::Raw.settings().bypass);
}
