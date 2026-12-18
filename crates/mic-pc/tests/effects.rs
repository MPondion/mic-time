use mic_dsp::{Gate, Preset, Settings};
use mic_pc::effects;

#[test]
fn saved_settings_come_back_exactly() {
    let mut odd = Preset::Gaming.settings();
    for (name, value) in [
        ("eq", "-3,1.5,0,4,-12"),
        ("gain", "6.5"),
        ("high-pass", "off"),
        ("steady", "max"),
        ("noise", "35"),
        ("ceiling", "-3"),
    ] {
        effects::set(&mut odd, name, value).unwrap();
    }
    for e in [
        Settings::default(),
        odd,
        Preset::Raw.settings(),
        Preset::Recording.settings(),
    ] {
        assert_eq!(effects::from_words(&effects::to_words(&e)), e);
    }
}

#[test]
fn a_damaged_saved_file_still_starts() {
    let e = effects::from_words(
        "noise banana\ngate -40\n\u{0}\u{1}junk\neq 1,2\nsteady loud\nauto off",
    );
    let want = Settings {
        gate: Some(Gate {
            threshold_db: -40.0,
            release_ms: 200.0,
            range_db: 30.0,
        }),
        auto_level: false,
        ..Settings::default()
    };
    assert_eq!(e, want);
    assert_eq!(effects::from_words(""), Settings::default());
}

#[test]
fn presets_and_bad_values_are_refused_clearly() {
    assert_eq!(
        effects::preset("gaming").unwrap(),
        Preset::Gaming.settings()
    );
    let err = effects::preset("loud").unwrap_err().to_string();
    assert!(err.contains("calls, gaming, recording or raw"), "{err}");
    let mut e = Settings::default();
    assert!(effects::set(&mut e, "noise", "banana").is_err());
    assert!(effects::set(&mut e, "volume", "3").is_err());
    assert_eq!(
        e,
        Settings::default(),
        "a refused change leaves settings alone"
    );
}
