//! Wire format of one audio packet. Everything is little-endian.
//!
//! | kind u8 | codec u8 | flags u8 | seq u32 | capture time u32 | [len u16] | audio | [previous audio] |
//!
//! `len` and the previous frame's audio are present only with `FLAG_REPEAT`.

use crate::SAMPLE_RATE;

const KIND_AUDIO: u8 = 1;
const FLAG_REPEAT: u8 = 1;
const FLAG_5MS: u8 = 2;
const HEADER: usize = 11;

/// Datagrams stay below this so they are never split by the network.
pub const MAX_PACKET: usize = 1_200;
pub const MAX_AUDIO: usize = MAX_PACKET - HEADER - 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Opus,
    Pcm16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLen {
    Ms5,
    Ms10,
}

impl FrameLen {
    pub const fn samples(self) -> usize {
        self.micros() as usize * SAMPLE_RATE as usize / 1_000_000
    }
    pub const fn micros(self) -> i64 {
        match self {
            FrameLen::Ms5 => 5_000,
            FrameLen::Ms10 => 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioPacket<'a> {
    pub codec: Codec,
    pub frame: FrameLen,
    pub seq: u32,
    /// Capture time of the first sample, in 48 kHz samples, wrapping.
    pub capture_time: u32,
    pub audio: &'a [u8],
    /// The audio of frame `seq - 1`, repeated to survive a lost packet.
    pub previous: Option<&'a [u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketError {
    TooShort,
    TooLong,
    Unknown,
    BadLength,
}

impl<'a> AudioPacket<'a> {
    /// Writes the packet into `out` and returns its size.
    pub fn write(&self, out: &mut [u8; MAX_PACKET]) -> Result<usize, PacketError> {
        let extra = self.previous.map_or(0, |p| p.len() + 2);
        let total = HEADER + self.audio.len() + extra;
        if total > MAX_PACKET {
            return Err(PacketError::TooLong);
        }
        if self.audio.is_empty() || self.previous.is_some_and(|p| p.is_empty()) {
            return Err(PacketError::BadLength);
        }
        let mut flags = 0;
        if self.previous.is_some() {
            flags |= FLAG_REPEAT;
        }
        if self.frame == FrameLen::Ms5 {
            flags |= FLAG_5MS;
        }
        out[0] = KIND_AUDIO;
        out[1] = match self.codec {
            Codec::Opus => 0,
            Codec::Pcm16 => 1,
        };
        out[2] = flags;
        out[3..7].copy_from_slice(&self.seq.to_le_bytes());
        out[7..11].copy_from_slice(&self.capture_time.to_le_bytes());
        let mut at = HEADER;
        if self.previous.is_some() {
            out[at..at + 2].copy_from_slice(&(self.audio.len() as u16).to_le_bytes());
            at += 2;
        }
        out[at..at + self.audio.len()].copy_from_slice(self.audio);
        at += self.audio.len();
        if let Some(p) = self.previous {
            out[at..at + p.len()].copy_from_slice(p);
        }
        Ok(total)
    }

    /// Reads untrusted bytes. Never panics.
    pub fn parse(data: &'a [u8]) -> Result<Self, PacketError> {
        if data.len() > MAX_PACKET {
            return Err(PacketError::TooLong);
        }
        let (head, body) = data
            .split_first_chunk::<HEADER>()
            .ok_or(PacketError::TooShort)?;
        let codec = match (head[0], head[1]) {
            (KIND_AUDIO, 0) => Codec::Opus,
            (KIND_AUDIO, 1) => Codec::Pcm16,
            _ => return Err(PacketError::Unknown),
        };
        let flags = head[2];
        if flags & !(FLAG_REPEAT | FLAG_5MS) != 0 {
            return Err(PacketError::Unknown);
        }
        let frame = if flags & FLAG_5MS != 0 {
            FrameLen::Ms5
        } else {
            FrameLen::Ms10
        };
        let (audio, previous) = if flags & FLAG_REPEAT != 0 {
            let (len, rest) = body.split_first_chunk::<2>().ok_or(PacketError::TooShort)?;
            let (a, p) = rest
                .split_at_checked(u16::from_le_bytes(*len) as usize)
                .ok_or(PacketError::BadLength)?;
            (a, Some(p))
        } else {
            (body, None)
        };
        if audio.is_empty() || previous.is_some_and(|p| p.is_empty()) {
            return Err(PacketError::BadLength);
        }
        if codec == Codec::Pcm16 {
            let want = frame.samples() * 2;
            if audio.len() != want || previous.is_some_and(|p| p.len() != want) {
                return Err(PacketError::BadLength);
            }
        }
        Ok(Self {
            codec,
            frame,
            seq: u32::from_le_bytes([head[3], head[4], head[5], head[6]]),
            capture_time: u32::from_le_bytes([head[7], head[8], head[9], head[10]]),
            audio,
            previous,
        })
    }
}
