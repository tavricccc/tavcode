//! A value that eases to where it should be, and turns around from where it is.

use std::time::{Duration, Instant};

/// Used unless a slide is given its own times.
const DURATION: Duration = Duration::from_millis(340);

pub struct Slide {
    from: f32,
    target: f32,
    start: Instant,
    /// How long it takes to open, and to close.
    times: (Duration, Duration),
}

/// The curve everything that moves follows (`--ios-spring`): cubic-bezier(.32, .72, 0, 1).
pub fn curve(time: f32) -> f32 {
    let time = time.clamp(0.0, 1.0);
    let axis = |a: f32, b: f32, s: f32| {
        let rest = 1.0 - s;
        3.0 * rest * rest * s * a + 3.0 * rest * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let middle = (low + high) / 2.0;
        if axis(0.32, 0.0, middle) < time { low = middle } else { high = middle }
    }
    if time == 1.0 { 1.0 } else { axis(0.72, 1.0, (low + high) / 2.0) }
}

impl Slide {
    pub fn new(at: f32) -> Self {
        Self::timed(at, DURATION, DURATION)
    }

    pub fn timed(at: f32, open: Duration, close: Duration) -> Self {
        Self { from: at, target: at, start: Instant::now(), times: (open, close) }
    }

    pub fn running(&self) -> bool {
        self.from != self.target
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Puts it somewhere at once, as under a finger.
    pub fn hold(&mut self, at: f32) {
        (self.from, self.target) = (at, at);
    }

    pub fn to(&mut self, target: f32, now: Instant) -> f32 {
        let time = if self.target >= self.from { self.times.0 } else { self.times.1 };
        let progress = (now.duration_since(self.start).as_secs_f32() / time.as_secs_f32()).min(1.0);
        let value = self.target + (self.from - self.target) * (1.0 - curve(progress));
        if target != self.target || progress == 1.0 {
            self.from = value;
            self.start = now;
            self.target = target;
        }
        value
    }

    /// 1 when open, 0 when closed.
    pub fn sample(&mut self, open: bool, now: Instant) -> f32 {
        self.to(f32::from(u8::from(open)), now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversing_keeps_the_current_position() {
        let mut slide = Slide::new(0.0);
        let start = Instant::now();
        assert_eq!(slide.sample(true, start), 0.0);
        let mid = start + Duration::from_millis(100);
        let value = slide.sample(true, mid);
        assert!(value > 0.0 && value < 1.0);
        assert_eq!(slide.sample(false, mid), value);
        assert_eq!(slide.sample(false, mid + DURATION), 0.0);
        assert!(!slide.running());
    }

    #[test]
    fn letting_go_continues_from_the_finger() {
        let mut slide = Slide::new(1.0);
        let start = Instant::now();
        slide.hold(0.4);
        assert_eq!(slide.sample(false, start), 0.4);
        assert!(slide.running());
        assert_eq!(slide.sample(false, start + DURATION), 0.0);
    }
}
