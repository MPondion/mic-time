//! Opus and uncompressed audio behind one encoder and one decoder.

#![forbid(unsafe_code)]

use mic_core::packet::{Codec, FrameLen, MAX_AUDIO};
use mic_core::playout::FrameDecoder;
use opusic_c::{Application, Bandwidth, Bitrate, Channels, ErrorCode, SampleRate, Signal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Low,
    Balanced,
    High,
    Uncompressed,
}

impl Quality {
    fn opus(self) -> (u32, Bandwidth) {
        match self {
            Quality::Low => (32_000, Bandwidth::Wide),
            Quality::Balanced => (64_000, Bandwidth::Superwide),
            Quality::High | Quality::Uncompressed => (96_000, Bandwidth::Full),
        }
    }

    pub fn codec(self) -> Codec {
        match self {
            Quality::Uncompressed => Codec::Pcm16,
            _ => Codec::Opus,
        }
    }
}

pub struct Encoder {
    opus: Option<opusic_c::Encoder>,
    frame: FrameLen,
}

impl Encoder {
    pub fn new(quality: Quality, frame: FrameLen) -> Result<Self, ErrorCode> {
        Self::with_complexity(quality, frame, 10)
    }

    /// Like `new`, with Opus's computational complexity (0 to 10, default 10).
    /// Lower costs less CPU for slightly lower quality at the same size.
    pub fn with_complexity(
        quality: Quality,
        frame: FrameLen,
        complexity: u8,
    ) -> Result<Self, ErrorCode> {
        let opus = if quality.codec() == Codec::Opus {
            let mut e =
                opusic_c::Encoder::new(Channels::Mono, SampleRate::Hz48000, Application::LowDelay)?;
            let (rate, bandwidth) = quality.opus();
            e.set_bitrate(Bitrate::Value(rate))?;
            e.set_bandwidth(bandwidth)?;
            e.set_signal(Signal::Voice)?;
            e.set_complexity(complexity)?;
            Some(e)
        } else {
            None
        };
        Ok(Self { opus, frame })
    }

    /// Encodes exactly one frame and returns the bytes used.
    pub fn encode(&mut self, pcm: &[f32], out: &mut [u8; MAX_AUDIO]) -> Result<usize, ErrorCode> {
        assert_eq!(pcm.len(), self.frame.samples(), "encode takes whole frames");
        match &mut self.opus {
            Some(e) => e.encode_float_to_slice(pcm, out),
            None => {
                for (s, b) in pcm.iter().zip(out.as_chunks_mut::<2>().0) {
                    let v = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    *b = v.to_le_bytes();
                }
                Ok(pcm.len() * 2)
            }
        }
    }
}

pub struct Decoder {
    opus: opusic_c::Decoder,
    last: Codec,
    tail: [f32; mic_core::MAX_FRAME_SAMPLES],
}

impl Decoder {
    pub fn new() -> Result<Self, ErrorCode> {
        Ok(Self {
            opus: opusic_c::Decoder::new(Channels::Mono, SampleRate::Hz48000)?,
            last: Codec::Opus,
            tail: [0.0; mic_core::MAX_FRAME_SAMPLES],
        })
    }
}

impl FrameDecoder for Decoder {
    fn decode(&mut self, codec: Codec, data: &[u8], out: &mut [f32]) -> bool {
        self.last = codec;
        match codec {
            // Empty input means "lost packet" to Opus, so it is never passed here.
            Codec::Opus => {
                !data.is_empty()
                    && self.opus.decode_float_to_slice(data, out, false) == Ok(out.len())
            }
            Codec::Pcm16 => {
                if data.len() != out.len() * 2 {
                    return false;
                }
                for (o, b) in out.iter_mut().zip(data.as_chunks::<2>().0) {
                    *o = f32::from(i16::from_le_bytes(*b)) / 32_768.0;
                }
                self.tail[..out.len()].copy_from_slice(out);
                true
            }
        }
    }

    fn conceal(&mut self, out: &mut [f32]) {
        let done = match self.last {
            Codec::Opus => self.opus.decode_float_to_slice(&[], out, false) == Ok(out.len()),
            Codec::Pcm16 => {
                // Play the last frame backwards: no jump at the join. Then fade.
                let n = out.len();
                for (o, t) in out.iter_mut().zip(self.tail[..n].iter().rev()) {
                    *o = t * 0.6;
                }
                self.tail[..n].copy_from_slice(out);
                true
            }
        };
        if !done {
            out.fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodes and decodes a tone, then finds the best-aligned error.
    fn tone_error(quality: Quality, frame: FrameLen, freq: f32) -> f32 {
        let n = frame.samples();
        let mut e = Encoder::new(quality, frame).unwrap();
        let mut d = Decoder::new().unwrap();
        let input: Vec<f32> = (0..n * 100)
            .map(|i| (i as f32 * freq * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let mut output = Vec::new();
        let mut bytes = [0; MAX_AUDIO];
        for f in input.chunks_exact(n) {
            let len = e.encode(f, &mut bytes).unwrap();
            let mut out = vec![0.0; n];
            assert!(d.decode(quality.codec(), &bytes[..len], &mut out));
            output.extend(out);
        }
        (0..400)
            .map(|shift| {
                let pairs = input[10_000..20_000].iter().zip(&output[10_000 + shift..]);
                (pairs.map(|(a, b)| (a - b).powi(2)).sum::<f32>() / 10_000.0).sqrt()
            })
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn every_quality_and_frame_length_survives_a_round_trip() {
        for q in [
            Quality::Low,
            Quality::Balanced,
            Quality::High,
            Quality::Uncompressed,
        ] {
            for f in [FrameLen::Ms5, FrameLen::Ms10] {
                let err = tone_error(q, f, 440.0);
                assert!(err < 0.02, "{q:?} {f:?}: error {err}");
            }
        }
    }

    /// Encodes 100 frames of a voice-like mix and returns (total bytes, error).
    fn sized_round_trip(mut e: Encoder) -> (usize, f32) {
        let mut d = Decoder::new().unwrap();
        let input: Vec<f32> = (0..48_000)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                ((t * 220.0 * std::f32::consts::TAU).sin() * 0.3
                    + (t * 1_330.0 * std::f32::consts::TAU).sin() * 0.1)
                    * (1.0 + (t * 3.0 * std::f32::consts::TAU).sin())
                    / 2.0
            })
            .collect();
        let (mut total, mut output, mut bytes) = (0, Vec::new(), [0; MAX_AUDIO]);
        for f in input.as_chunks::<480>().0 {
            let len = e.encode(f, &mut bytes).unwrap();
            total += len;
            let mut out = vec![0.0; 480];
            assert!(d.decode(Codec::Opus, &bytes[..len], &mut out));
            output.extend(out);
        }
        let err = (0..400)
            .map(|shift| {
                let pairs = input[10_000..30_000].iter().zip(&output[10_000 + shift..]);
                (pairs.map(|(a, b)| (a - b).powi(2)).sum::<f32>() / 20_000.0).sqrt()
            })
            .fold(f32::MAX, f32::min);
        (total, err)
    }

    #[test]
    fn lower_complexity_still_decodes_at_the_same_size() {
        let (base, _) = sized_round_trip(Encoder::new(Quality::Balanced, FrameLen::Ms10).unwrap());
        for c in [5, 8] {
            let mut e = Encoder::with_complexity(Quality::Balanced, FrameLen::Ms10, c).unwrap();
            assert_eq!(e.opus.as_mut().unwrap().get_complexity().unwrap(), c);
            let (size, err) = sized_round_trip(e);
            assert!(err < 0.03, "complexity {c}: error {err}");
            let ratio = size as f32 / base as f32;
            assert!(
                (0.9..=1.1).contains(&ratio),
                "complexity {c}: size ratio {ratio}"
            );
        }
    }

    #[test]
    fn lookahead_is_the_low_delay_one() {
        let mut e = Encoder::new(Quality::Balanced, FrameLen::Ms10).unwrap();
        assert_eq!(e.opus.as_mut().unwrap().get_look_ahead().unwrap(), 120); // 2.5 ms
    }

    #[test]
    fn concealment_fades_out() {
        for q in [Quality::High, Quality::Uncompressed] {
            let mut e = Encoder::new(q, FrameLen::Ms10).unwrap();
            let mut d = Decoder::new().unwrap();
            let mut bytes = [0; MAX_AUDIO];
            let mut out = [0f32; 480];
            let tone: [f32; 480] =
                std::array::from_fn(|i| (i as f32 * std::f32::consts::TAU / 48.0).sin() * 0.5);
            for _ in 0..20 {
                let len = e.encode(&tone, &mut bytes).unwrap();
                d.decode(q.codec(), &bytes[..len], &mut out);
            }
            let peak = |o: &[f32]| o.iter().fold(0f32, |m, s| m.max(s.abs()));
            d.conceal(&mut out);
            assert!(peak(&out) > 0.1, "{q:?}: first gap should be covered");
            for _ in 0..30 {
                d.conceal(&mut out);
            }
            assert!(peak(&out) < 0.05, "{q:?}: should fade, peak {}", peak(&out));
        }
    }

    #[test]
    fn damaged_audio_is_refused_without_panicking() {
        let mut d = Decoder::new().unwrap();
        let mut out = [0f32; 480];
        assert!(!d.decode(Codec::Opus, &[], &mut out));
        assert!(!d.decode(Codec::Pcm16, &[0; 7], &mut out));
        let mut x = 1u32;
        for len in 1..600usize {
            let junk: Vec<u8> = (0..len)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (x >> 24) as u8
                })
                .collect();
            d.decode(Codec::Opus, &junk, &mut out);
        }
    }
}
