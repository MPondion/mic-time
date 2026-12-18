//! Messages inside the sealed datagrams of `mic-link`. Once paired and
//! connected, the PC sends a hello every second; the phone answers with its
//! status and sends audio while hellos keep coming.
//!
//! These bytes are only ever read after `mic-link` has decrypted and
//! authenticated them, but are still checked as if untrusted.

#![forbid(unsafe_code)]

use std::net::IpAddr;

use mic_codec::Quality;
use mic_core::packet::FrameLen;

/// No hello for this long means the PC is gone.
pub const TIMEOUT_US: i64 = 3_000_000;

const VERSION: u8 = 2;
const KIND_HELLO: u8 = 2;
const KIND_STATUS: u8 = 3;
const FLAG_REPEAT: u8 = 1;
const FLAG_5MS: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub quality: Quality,
    pub frame: FrameLen,
    /// Send every frame twice.
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub settings: Settings,
    /// Returned unchanged, to measure the round trip.
    pub stamp: u32,
}

impl Hello {
    pub const SIZE: usize = 8;

    pub fn write(&self) -> [u8; Self::SIZE] {
        let mut out = [0; Self::SIZE];
        out[0] = KIND_HELLO;
        out[1] = VERSION;
        out[2] = match self.settings.quality {
            Quality::Low => 0,
            Quality::Balanced => 1,
            Quality::High => 2,
            Quality::Uncompressed => 3,
        };
        if self.settings.repeat {
            out[3] |= FLAG_REPEAT;
        }
        if self.settings.frame == FrameLen::Ms5 {
            out[3] |= FLAG_5MS;
        }
        out[4..8].copy_from_slice(&self.stamp.to_le_bytes());
        out
    }

    /// Reads untrusted bytes. Anything unexpected is refused.
    pub fn parse(data: &[u8]) -> Option<Self> {
        let d: &[u8; Self::SIZE] = data.try_into().ok()?;
        if d[0] != KIND_HELLO || d[1] != VERSION || d[3] & !(FLAG_REPEAT | FLAG_5MS) != 0 {
            return None;
        }
        let settings = Settings {
            quality: match d[2] {
                0 => Quality::Low,
                1 => Quality::Balanced,
                2 => Quality::High,
                3 => Quality::Uncompressed,
                _ => return None,
            },
            frame: if d[3] & FLAG_5MS != 0 {
                FrameLen::Ms5
            } else {
                FrameLen::Ms10
            },
            repeat: d[3] & FLAG_REPEAT != 0,
        };
        // Two uncompressed 10 ms frames do not fit in one packet.
        if settings.repeat
            && settings.quality == Quality::Uncompressed
            && settings.frame == FrameLen::Ms10
        {
            return None;
        }
        Some(Self {
            settings,
            stamp: u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneState {
    Live,
    /// The phone could not open its microphone.
    MicFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: PhoneState,
    pub muted: bool,
    pub stamp: u32,
    /// Age of the newest sound when the phone hands it over. Zero if unknown.
    pub mic_delay_us: u32,
}

impl Status {
    pub const SIZE: usize = 12;

    pub fn write(&self) -> [u8; Self::SIZE] {
        let mut out = [0; Self::SIZE];
        out[0] = KIND_STATUS;
        out[1] = VERSION;
        out[2] = match self.state {
            PhoneState::Live => 0,
            PhoneState::MicFailed => 1,
        };
        out[3] = u8::from(self.muted);
        out[4..8].copy_from_slice(&self.stamp.to_le_bytes());
        out[8..12].copy_from_slice(&self.mic_delay_us.to_le_bytes());
        out
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        let d: &[u8; Self::SIZE] = data.try_into().ok()?;
        if d[0] != KIND_STATUS || d[1] != VERSION || d[3] > 1 {
            return None;
        }
        Some(Self {
            state: match d[2] {
                0 => PhoneState::Live,
                1 => PhoneState::MicFailed,
                _ => return None,
            },
            muted: d[3] == 1,
            stamp: u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
            mic_delay_us: u32::from_le_bytes([d[8], d[9], d[10], d[11]]),
        })
    }
}

/// Home and office networks only, never the public internet.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback(),
        IpAddr::V6(a) => a.is_unique_local() || a.is_unicast_link_local() || a.is_loopback(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_and_junk_is_refused() {
        let h = Hello {
            settings: Settings {
                quality: Quality::High,
                frame: FrameLen::Ms5,
                repeat: true,
            },
            stamp: 77,
        };
        assert_eq!(Hello::parse(&h.write()), Some(h));
        let s = Status {
            state: PhoneState::MicFailed,
            muted: true,
            stamp: 9,
            mic_delay_us: 6_400,
        };
        assert_eq!(Status::parse(&s.write()), Some(s));
        assert_eq!(Status::parse(&h.write()), None);
        assert_eq!(Hello::parse(&s.write()), None);
        for i in 0..Hello::SIZE {
            assert_eq!(Hello::parse(&h.write()[..i]), None);
        }
        let mut bad = h.write();
        bad[3] = 0x80;
        assert_eq!(Hello::parse(&bad), None);
        let mut too_big = h.write();
        too_big[2] = 3;
        too_big[3] = FLAG_REPEAT;
        assert_eq!(
            Hello::parse(&too_big),
            None,
            "two uncompressed 10 ms frames"
        );
    }

    #[test]
    fn the_public_internet_is_not_local() {
        for a in ["8.8.8.8", "2001:4860::1"] {
            assert!(!is_local(a.parse().unwrap()));
        }
        for a in [
            "192.168.1.131",
            "10.0.0.2",
            "127.0.0.1",
            "fe80::1",
            "fd00::5",
        ] {
            assert!(is_local(a.parse().unwrap()));
        }
    }
}
