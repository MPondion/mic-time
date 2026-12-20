//! The phone encodes at Opus complexity 5 (Liam, 2026-12-20): measured on the A54 as 2 to 3
//! points of one core less than the default 10, at the same packet size and no added delay.
use mic_android::engine::OPUS_COMPLEXITY;

#[test]
fn the_phone_encodes_at_complexity_5() {
    assert_eq!(OPUS_COMPLEXITY, 5);
}
