//! The microphone hands over sound in small bursts; the engine should wake
//! once per frame of sound, not once per burst.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use mic_android::engine::{Sink, Tap, wake_due};

#[test]
fn a_burst_inside_a_frame_does_not_wake() {
    assert!(!wake_due(0, 96, 480));
    assert!(!wake_due(384, 479, 480));
}

#[test]
fn completing_a_frame_wakes() {
    assert!(wake_due(384, 480, 480));
    assert!(wake_due(400, 1000, 480));
    assert!(wake_due(900, 960, 480));
}

#[test]
fn two_millisecond_bursts_wake_once_per_ten_millisecond_frame() {
    let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(24_000);
    let wakes = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let (w, d) = (wakes.clone(), done.clone());
    let engine = std::thread::spawn(move || {
        while !d.load(Ordering::SeqCst) {
            std::thread::park_timeout(Duration::from_secs(1));
            if d.load(Ordering::SeqCst) {
                break;
            }
            w.fetch_add(1, Ordering::SeqCst);
            // Take whole frames, as the engine does.
            while consumer.slots() >= 480 {
                consumer.read_chunk(480).unwrap().commit_all();
            }
        }
    });
    let mut sink = Sink {
        samples: producer,
        tap: Arc::new(Tap::default()),
        engine: engine.thread().clone(),
        frame: 480,
    };
    // 100 frames, in 2 ms bursts.
    for _ in 0..500 {
        sink.push(&[0.1; 96]);
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(50));
    done.store(true, Ordering::SeqCst);
    engine.thread().unpark();
    engine.join().unwrap();
    let n = wakes.load(Ordering::SeqCst);
    assert!((95..=105).contains(&n), "{n} wakes for 100 frames");
}
