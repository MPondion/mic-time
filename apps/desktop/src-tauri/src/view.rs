//! Everything the panel and the tray show, as plain data.

use serde::Serialize;

use crate::prefs::{Hotkey, WindowMode};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub screen: Screen,
    pub phone: Option<String>,
    /// Muted on this PC. The phone has its own mute.
    pub muted: bool,
    /// Estimated delay from the phone's microphone to this PC's output.
    pub delay_ms: Option<u32>,
    /// `low`, `balanced` or `high`.
    pub quality: String,
    pub effects: EffectsView,
    /// The preset the effects match exactly, if any.
    pub preset: Option<String>,
    pub output: Option<OutputView>,
    /// What to pick as the microphone in other programs.
    pub listen_to: Option<String>,
    pub start_with_windows: bool,
    pub window: WindowMode,
    pub hotkeys: Vec<Hotkey>,
    pub connection: ConnectionView,
}

/// Breaks in the sound over the last hour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    /// Nothing came from the phone.
    pub network: u32,
    /// This PC was too busy to play.
    pub pc: u32,
    pub longest_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Screen {
    /// `missing` names the output that was chosen and is gone.
    ChooseOutput {
        missing: Option<String>,
    },
    NoPhone,
    /// The person hung up.
    Disconnected,
    Searching,
    Several {
        phones: Vec<PhoneView>,
    },
    Calling,
    Pairing {
        phone: String,
        code: String,
    },
    Live,
    PhoneMuted,
    MicFailed,
    Lost,
    Retrying {
        why: String,
    },
    Forgotten,
    Failed {
        why: String,
    },
}

/// A phone, paired or nearby. Two can have the same name, never the same id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PhoneView {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectsView {
    /// 0 to 100.
    pub noise: u8,
    pub gain_db: f32,
    pub gate_db: Option<f32>,
    pub echo: bool,
    pub steady: String,
    pub auto_level: bool,
    /// The other effects are skipped.
    pub bypass: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputView {
    pub id: String,
    pub name: String,
    pub is_virtual: bool,
}

/// The tray icon to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tray {
    /// Nothing happens until the person does something.
    Off,
    /// Looking for the phone, or calling it.
    Waiting,
    Live,
    Muted,
}

pub fn tray(v: &View) -> Tray {
    match v.screen {
        Screen::Live if v.muted => Tray::Muted,
        Screen::Live => Tray::Live,
        Screen::PhoneMuted => Tray::Muted,
        Screen::ChooseOutput { .. }
        | Screen::NoPhone
        | Screen::Disconnected
        | Screen::Forgotten
        | Screen::Failed { .. }
        | Screen::MicFailed => Tray::Off,
        Screen::Searching
        | Screen::Several { .. }
        | Screen::Calling
        | Screen::Pairing { .. }
        | Screen::Lost
        | Screen::Retrying { .. } => Tray::Waiting,
    }
}

/// The recording end of a virtual cable, from the name of its playback end.
/// `None` when the name does not say.
pub fn listen_to(output_name: &str) -> Option<String> {
    let name = output_name.split(" (").next()?.trim();
    let stem = name.strip_suffix("Input")?;
    (!stem.trim().is_empty()).then(|| format!("{stem}Output"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(screen: Screen, muted: bool) -> View {
        View {
            screen,
            phone: None,
            muted,
            delay_ms: None,
            quality: "balanced".into(),
            effects: EffectsView {
                noise: 80,
                gain_db: 0.0,
                gate_db: None,
                echo: true,
                steady: "medium".into(),
                auto_level: true,
                bypass: false,
            },
            preset: None,
            output: None,
            listen_to: None,
            start_with_windows: false,
            window: WindowMode::Window,
            hotkeys: vec![],
            connection: ConnectionView::default(),
        }
    }

    #[test]
    fn the_other_end_of_a_cable_is_named() {
        assert_eq!(
            listen_to("CABLE Input (VB-Audio Virtual Cable)").as_deref(),
            Some("CABLE Output")
        );
        assert_eq!(
            listen_to("Voicemeeter Input (VB-Audio Voicemeeter VAIO)").as_deref(),
            Some("Voicemeeter Output")
        );
        assert_eq!(listen_to("Speakers (Realtek(R) Audio)"), None);
        assert_eq!(listen_to("Input (Something)"), None);
    }

    #[test]
    fn the_tray_is_only_live_when_the_voice_gets_through() {
        let t = |s, m| tray(&view(s, m));
        assert_eq!(t(Screen::Live, false), Tray::Live);
        assert_eq!(t(Screen::Live, true), Tray::Muted);
        assert_eq!(t(Screen::PhoneMuted, false), Tray::Muted);
        for s in [
            Screen::ChooseOutput { missing: None },
            Screen::NoPhone,
            Screen::Disconnected,
            Screen::Forgotten,
            Screen::Failed { why: "x".into() },
            Screen::MicFailed,
        ] {
            assert_eq!(t(s, false), Tray::Off);
        }
        for s in [
            Screen::Searching,
            Screen::Several { phones: vec![] },
            Screen::Calling,
            Screen::Lost,
            Screen::Retrying { why: "x".into() },
        ] {
            // Muted while waiting is still waiting.
            assert_eq!(t(s, true), Tray::Waiting);
        }
    }

    #[test]
    fn the_panel_gets_the_names_it_expects() {
        let v = view(
            Screen::Pairing {
                phone: "A54".into(),
                code: "123 456".into(),
            },
            false,
        );
        let j = serde_json::to_value(v).unwrap();
        assert_eq!(j["screen"]["kind"], "pairing");
        assert_eq!(j["screen"]["code"], "123 456");
        assert_eq!(j["effects"]["gainDb"], 0.0);
        assert_eq!(j["startWithWindows"], false);
        let j = serde_json::to_value(Screen::ChooseOutput { missing: None }).unwrap();
        assert_eq!(j["kind"], "chooseOutput");
    }
}
