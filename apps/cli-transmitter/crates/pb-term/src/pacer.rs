//! Drift-free frame clock: frame `i` is due at `start + i / fps`, measured
//! from the first frame, so rounding never accumulates.

use std::time::{Duration, Instant};

use crate::sys;

/// Time source, injectable for tests.
pub trait Clock {
    /// Monotonic time since an arbitrary origin.
    fn now(&mut self) -> Duration;
    fn sleep(&mut self, d: Duration);
}

/// `std::time::Instant` and `std::thread::sleep`. While one exists, Windows'
/// timer resolution is raised to 1 ms.
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        sys::timer_begin();
        SystemClock { origin: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SystemClock {
    fn drop(&mut self) {
        sys::timer_end();
    }
}

impl Clock for SystemClock {
    fn now(&mut self) -> Duration {
        self.origin.elapsed()
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

pub struct Pacer<C: Clock = SystemClock> {
    clock: C,
    fps: f64,
    start: Option<Duration>,
    last: u64,
    late: u64,
}

impl Pacer<SystemClock> {
    /// `fps` is clamped to 0.1 ..= 1000.
    pub fn new(fps: f64) -> Self {
        Pacer::with_clock(fps, SystemClock::new())
    }
}

impl<C: Clock> Pacer<C> {
    pub fn with_clock(fps: f64, clock: C) -> Self {
        let fps = if fps.is_finite() { fps.clamp(0.1, 1000.0) } else { 10.0 };
        Pacer { clock, fps, start: None, last: 0, late: 0 }
    }

    /// Wait until the next frame is due and return its index on the timeline
    /// (0 for the first call, which returns at once). If the caller fell
    /// behind by one or more whole frame periods, the missed slots are skipped
    /// (and counted as late) instead of being shown in a burst.
    pub fn wait_next(&mut self) -> u64 {
        let now = self.clock.now();
        let Some(start) = self.start else {
            self.start = Some(now);
            self.last = 0;
            return 0;
        };
        let target = self.last + 1;
        let elapsed = now.saturating_sub(start).as_secs_f64();
        let current_slot = (elapsed * self.fps).floor() as u64;
        if current_slot > target {
            self.late += current_slot - target;
            self.last = current_slot;
            return current_slot;
        }
        let deadline = start + Duration::from_secs_f64(target as f64 / self.fps);
        if deadline > now {
            self.clock.sleep(deadline - now);
        }
        self.last = target;
        target
    }

    /// Timeline slots skipped so far because the caller was too slow.
    pub fn late_frames(&self) -> u64 {
        self.late
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Fake {
        now: Duration,
        slept: Vec<Duration>,
    }
    #[derive(Clone, Default)]
    struct FakeClock(Rc<RefCell<Fake>>);
    impl FakeClock {
        fn advance(&self, ms: u64) {
            self.0.borrow_mut().now += Duration::from_millis(ms);
        }
        fn slept_ms(&self) -> Vec<u64> {
            self.0.borrow().slept.iter().map(|d| d.as_millis() as u64).collect()
        }
    }
    impl Clock for FakeClock {
        fn now(&mut self) -> Duration {
            self.0.borrow().now
        }
        fn sleep(&mut self, d: Duration) {
            let mut f = self.0.borrow_mut();
            f.now += d;
            f.slept.push(d);
        }
    }

    #[test]
    fn steady_frames_sleep_to_each_deadline() {
        let clock = FakeClock::default();
        clock.advance(1234); // arbitrary origin
        let mut p = Pacer::with_clock(10.0, clock.clone());
        assert_eq!(p.wait_next(), 0);
        clock.advance(30); // work
        assert_eq!(p.wait_next(), 1);
        clock.advance(99);
        assert_eq!(p.wait_next(), 2);
        assert_eq!(p.wait_next(), 3);
        assert_eq!(clock.slept_ms(), vec![70, 1, 100]);
        assert_eq!(p.late_frames(), 0);
    }

    #[test]
    fn slightly_late_frame_is_shown_at_once_without_skipping() {
        let clock = FakeClock::default();
        let mut p = Pacer::with_clock(10.0, clock.clone());
        assert_eq!(p.wait_next(), 0);
        clock.advance(150); // frame 1 was due at 100 ms
        assert_eq!(p.wait_next(), 1);
        assert!(clock.slept_ms().is_empty());
        // No drift: frame 2 is still due at 200 ms.
        assert_eq!(p.wait_next(), 2);
        assert_eq!(clock.slept_ms(), vec![50]);
        assert_eq!(p.late_frames(), 0);
    }

    #[test]
    fn falling_behind_skips_ahead_instead_of_bunching() {
        let clock = FakeClock::default();
        let mut p = Pacer::with_clock(10.0, clock.clone());
        assert_eq!(p.wait_next(), 0);
        clock.advance(450); // slots 1..=3 were missed; slot 4 began at 400 ms
        assert_eq!(p.wait_next(), 4);
        assert_eq!(p.late_frames(), 3);
        assert!(clock.slept_ms().is_empty());
        assert_eq!(p.wait_next(), 5);
        assert_eq!(clock.slept_ms(), vec![50]);
        assert_eq!(p.late_frames(), 3);
    }

    #[test]
    fn odd_rates_do_not_drift() {
        let clock = FakeClock::default();
        let mut p = Pacer::with_clock(30.0, clock.clone());
        for i in 0..=300u64 {
            assert_eq!(p.wait_next(), i);
        }
        let total: Duration = clock.0.borrow().slept.iter().sum();
        let err = (total.as_secs_f64() - 10.0).abs();
        assert!(err < 1e-6, "300 frames at 30 fps took {total:?}");
    }

    #[test]
    fn nonsense_rates_are_clamped() {
        let clock = FakeClock::default();
        let mut p = Pacer::with_clock(f64::NAN, clock.clone());
        p.wait_next();
        p.wait_next();
        assert_eq!(clock.slept_ms(), vec![100]);
    }
}
