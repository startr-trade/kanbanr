//! DEF-137 fixture: a test timed through a helper, and a deadline that is not a measurement.

use std::time::{Duration, Instant};

fn timed(f: impl Fn()) -> Duration {
    let started = Instant::now();
    f();
    started.elapsed()
}

/// Reported: the helper measures, the test asserts on it, and it carries no marker.
#[test]
fn timed_through_a_helper() {
    assert!(timed(|| ()) < Duration::from_millis(50));
}

/// Not reported: a deadline's remaining time measures nothing.
#[test]
fn a_deadline_is_not_a_measurement() {
    let deadline = Instant::now() + Duration::from_secs(1);
    assert!(deadline.saturating_duration_since(Instant::now()) <= Duration::from_secs(1));
}
