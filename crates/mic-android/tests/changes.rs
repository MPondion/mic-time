//! The app redraws only when what it shows changed. Sound levels and packet
//! counts change all the time and must not count.

use std::sync::atomic::Ordering;

use mic_android::engine::{Changes, Door, Saved, Shared, shown};
use mic_link::Identity;

fn setup() -> (Shared, Door, Changes) {
    let pc = Saved {
        key: [7; 32],
        name: "PC".into(),
    };
    (
        Shared::default(),
        Door::new(Identity::generate(), "Phone", vec![pc]),
        Changes::default(),
    )
}

#[test]
fn nothing_new_is_no_change() {
    let (s, d, c) = setup();
    let first = c.count(shown(&s, &d));
    assert_eq!(c.count(shown(&s, &d)), first);
}

#[test]
fn opening_and_closing_pairing_counts_as_a_change() {
    let (s, d, c) = setup();
    let a = c.count(shown(&s, &d));
    d.open_pairing();
    let b = c.count(shown(&s, &d));
    assert!(b > a);
    d.close_pairing();
    assert!(c.count(shown(&s, &d)) > b);
}

#[test]
fn forgetting_a_pc_counts_as_a_change() {
    let (s, d, c) = setup();
    let a = c.count(shown(&s, &d));
    d.forget(&[7; 32]);
    assert!(c.count(shown(&s, &d)) > a);
}

#[test]
fn going_live_muting_and_errors_count_as_changes() {
    let (s, d, c) = setup();
    let a = c.count(shown(&s, &d));
    s.view.lock().unwrap().live = true;
    let b = c.count(shown(&s, &d));
    assert!(b > a);
    s.muted.store(true, Ordering::Relaxed);
    let m = c.count(shown(&s, &d));
    assert!(m > b);
    s.view.lock().unwrap().error = "no microphone".into();
    assert!(c.count(shown(&s, &d)) > m);
}

#[test]
fn packet_counts_and_delay_are_not_changes() {
    let (s, d, c) = setup();
    let a = c.count(shown(&s, &d));
    s.sent.fetch_add(100, Ordering::Relaxed);
    s.dropped.fetch_add(3, Ordering::Relaxed);
    s.mic_delay_us.store(7_000, Ordering::Relaxed);
    assert_eq!(c.count(shown(&s, &d)), a);
}
