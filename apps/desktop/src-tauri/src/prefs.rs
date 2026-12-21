//! How the person wants the window and the hotkeys. Kept in `desktop.json`.

use mic_pc::{Result, store};
use serde::{Deserialize, Serialize};

const FILE: &str = "desktop.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowMode {
    /// By the tray icon, gone when something else is clicked.
    Popup,
    /// Above every other window until closed.
    Pinned,
    /// An ordinary window with a taskbar button.
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Mute,
    Connect,
    Pair,
    Open,
}

impl Action {
    pub const ALL: [Action; 4] = [Action::Mute, Action::Connect, Action::Pair, Action::Open];

    fn suggested(self) -> Hotkey {
        let keys = match self {
            Action::Mute => "Ctrl+Alt+M",
            Action::Connect => "Ctrl+Alt+K",
            Action::Pair => "Ctrl+Alt+P",
            Action::Open => "Ctrl+Alt+O",
        };
        Hotkey {
            action: self,
            keys: keys.into(),
            on: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub action: Action,
    pub keys: String,
    /// Off until the person turns it on: a hotkey takes the keys from every
    /// other program, games included.
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub window: WindowMode,
    pub hotkeys: Vec<Hotkey>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            window: WindowMode::Window,
            hotkeys: Action::ALL.map(Action::suggested).into(),
        }
    }
}

/// Whether these keys may be a global hotkey. A plain letter would vanish
/// from everything the person types.
pub fn usable(keys: &str) -> bool {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let Some(key) = parts.pop().filter(|k| !k.is_empty()) else {
        return false;
    };
    let modifier = |p: &&str| ["Ctrl", "Alt", "Shift", "Super"].contains(p);
    if modifier(&key) || !parts.iter().all(modifier) {
        return false;
    }
    let function = key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    function || parts.iter().any(|p| *p != "Shift")
}

impl Prefs {
    /// The saved choices. Anything damaged goes back to its default.
    pub fn load() -> Self {
        let text = store::text(FILE).ok().flatten();
        text.map(|t| Self::read(&t)).unwrap_or_default()
    }

    fn read(text: &str) -> Self {
        let saved: Self = serde_json::from_str(text).unwrap_or_default();
        let hotkeys = Action::ALL
            .map(|a| {
                let own = |h: &&Hotkey| h.action == a && usable(&h.keys);
                let found = saved.hotkeys.iter().find(own).cloned();
                found.unwrap_or_else(|| a.suggested())
            })
            .into();
        Self { hotkeys, ..saved }
    }

    pub fn save(&self) -> Result<()> {
        store::save_text(FILE, &serde_json::to_string_pretty(self)?)
    }

    /// The same choices with one hotkey changed.
    pub fn with(&self, new: Hotkey) -> std::result::Result<Self, String> {
        if !usable(&new.keys) {
            return Err("Use Ctrl, Alt or the Windows key together with another key".into());
        }
        let clash = |h: &Hotkey| h.action != new.action && h.on && h.keys == new.keys;
        if new.on && self.hotkeys.iter().any(clash) {
            return Err(format!("{} already does something else here", new.keys));
        }
        let mut next = self.clone();
        for h in &mut next.hotkeys {
            if h.action == new.action {
                *h = new.clone();
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hotkey_never_takes_a_plain_letter() {
        for good in ["Ctrl+Alt+M", "F9", "Shift+F9", "Super+K", "Ctrl+Digit1"] {
            assert!(usable(good), "{good}");
        }
        for bad in [
            "M", "Shift+M", "Ctrl", "Ctrl+", "", "Hyper+M", "F25", "Ctrl+Alt",
        ] {
            assert!(!usable(bad), "{bad}");
        }
    }

    #[test]
    fn every_hotkey_starts_off_and_damage_is_repaired() {
        assert!(Prefs::default().hotkeys.iter().all(|h| !h.on));
        assert_eq!(Prefs::read("nonsense"), Prefs::default());
        let odd = r#"{"window":"pinned","hotkeys":[
            {"action":"mute","keys":"M","on":true},
            {"action":"open","keys":"F9","on":true}]}"#;
        let p = Prefs::read(odd);
        assert_eq!(p.window, WindowMode::Pinned);
        assert_eq!(p.hotkeys.len(), 4);
        assert!(!p.hotkeys[0].on, "a plain M must not be registered");
        assert_eq!((p.hotkeys[3].keys.as_str(), p.hotkeys[3].on), ("F9", true));
    }

    #[test]
    fn two_actions_cannot_share_keys() {
        let key = |action, keys: &str| Hotkey {
            action,
            keys: keys.into(),
            on: true,
        };
        let p = Prefs::default().with(key(Action::Mute, "F9")).unwrap();
        assert!(p.with(key(Action::Open, "F9")).is_err());
        assert!(p.with(key(Action::Mute, "F9")).is_ok());
        assert!(p.with(key(Action::Open, "Q")).is_err());
    }
}
