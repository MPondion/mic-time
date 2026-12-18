//! The phone's microphone, through AAudio.

use std::sync::atomic::Ordering;

use ndk::audio::{
    AudioCallbackResult, AudioDirection, AudioFormat, AudioInputPreset, AudioPerformanceMode,
    AudioSharingMode, AudioStream, AudioStreamBuilder, Clockid,
};

use crate::engine::{Microphone, Sink};

pub struct PhoneMicrophone;

impl Microphone for PhoneMicrophone {
    type Open = AudioStream;

    fn open(&self, mut sink: Sink) -> Result<(AudioStream, String), String> {
        let tap = sink.tap.clone();
        let engine = sink.engine.clone();
        let mut calls = 0u32;
        let stream = AudioStreamBuilder::new()
            .map_err(|e| format!("No audio system: {e}"))?
            .direction(AudioDirection::Input)
            .format(AudioFormat::PCM_Float)
            .channel_count(1)
            .sample_rate(48_000)
            .performance_mode(AudioPerformanceMode::LowLatency)
            // The system falls back to shared mode by itself.
            .sharing_mode(AudioSharingMode::Exclusive)
            // Usually the least processed sound.
            .input_preset(AudioInputPreset::VoiceRecognition)
            .data_callback(Box::new(move |stream, data, frames| {
                let n = usize::try_from(frames).unwrap_or(0);
                if n > 0 && !data.is_null() {
                    // SAFETY: AAudio passes `frames` mono floats, valid for this call.
                    let audio = unsafe { std::slice::from_raw_parts(data.cast::<f32>(), n) };
                    if calls.is_multiple_of(64)
                        && let Some(age) = newest_sample_age(stream)
                    {
                        sink.tap.delay_us.store(age, Ordering::Relaxed);
                    }
                    calls = calls.wrapping_add(1);
                    sink.push(audio);
                }
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(move |_, _| {
                tap.failed.store(true, Ordering::Relaxed);
                engine.unpark();
            }))
            .open_stream()
            .map_err(|e| format!("Could not open the microphone: {e}"))?;
        if stream.sample_rate() != 48_000
            || stream.channel_count() != 1
            || stream.format() != AudioFormat::PCM_Float
        {
            return Err("The microphone does not offer 48 kHz mono".into());
        }
        stream
            .request_start()
            .map_err(|e| format!("Could not start the microphone: {e}"))?;
        let about = format!(
            "{:?}, {:?}, {:.1} ms bursts, {:?}",
            stream.performance_mode(),
            stream.sharing_mode(),
            f64::from(stream.frames_per_burst()) / 48.0,
            stream.input_preset(),
        );
        Ok((stream, about))
    }
}

/// How long ago the last sample handed to us was recorded, in microseconds.
fn newest_sample_age(stream: &AudioStream) -> Option<u32> {
    let t = stream.timestamp(Clockid::Monotonic).ok()?;
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to fill in.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return None;
    }
    let now_ns = now.tv_sec * 1_000_000_000 + now.tv_nsec;
    let ahead = stream.frames_read() - t.frame_position;
    let recorded_ns = t.time_nanoseconds + ahead * 1_000_000_000 / 48_000;
    u32::try_from((now_ns - recorded_ns) / 1_000).ok()
}
