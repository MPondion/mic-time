//! The key store lives in `MIC_HOME`, which is one setting for the whole
//! process, so the cases run in order inside one test.

use mic_pc::store;

fn home() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mic-pc-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: set before any other thread of this test binary reads it.
    unsafe { std::env::set_var("MIC_HOME", &dir) };
    dir
}

#[test]
fn the_key_store_keeps_phones_and_choices() {
    let dir = home();
    let a = [1u8; 32];
    let b = [2u8; 32];

    // a saved phone comes back
    store::save(a, "Galaxy A54").unwrap();
    let phones = store::phones().unwrap();
    assert_eq!(phones.len(), 1);
    assert_eq!((phones[0].key, phones[0].name.as_str()), (a, "Galaxy A54"));

    // forgetting by name or by fingerprint removes it
    store::save(b, "Pixel").unwrap();
    assert_eq!(store::forget("galaxy a54").unwrap(), 1);
    assert_eq!(store::forget(&mic_link::fingerprint(&b)).unwrap(), 1);
    assert!(store::phones().unwrap().is_empty());

    // a garbled line is skipped, a good one kept
    let good = format!("{} Kept\n", "03".repeat(32));
    std::fs::write(
        dir.join("phones.txt"),
        format!("zz bad\n\u{0}\u{1}\n{good}"),
    )
    .unwrap();
    let phones = store::phones().unwrap();
    assert_eq!(phones.len(), 1);
    assert_eq!(phones[0].name, "Kept");

    // the chosen output is remembered
    assert_eq!(store::output().unwrap(), None);
    store::save_output("{0.0.0.00000000}.{abc}").unwrap();
    assert_eq!(
        store::output().unwrap().as_deref(),
        Some("{0.0.0.00000000}.{abc}")
    );

    // and the quality
    assert_eq!(store::quality().unwrap(), None);
    store::save_quality("high").unwrap();
    assert_eq!(store::quality().unwrap().as_deref(), Some("high"));

    // the identity is made once and stays the same
    let first = store::identity().unwrap().public;
    assert_eq!(store::identity().unwrap().public, first);
}
