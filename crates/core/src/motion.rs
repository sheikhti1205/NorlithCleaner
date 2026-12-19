//! Pure motion primitives shared by every animated surface.
//!
//! Time is always supplied by the caller in milliseconds. Nothing here reads a
//! clock, allocates a thread, or touches Windows, so behavior can be pinned and
//! tested frame by frame.

/// Largest frame gap a spring integrates in one step.
pub const MAX_FRAME_MS: f32 = 100.0;

const SPRING_SUBSTEP_SECONDS: f32 = 0.004;
const SPRING_SETTLE_DISTANCE: f32 = 0.001;
const SPRING_SETTLE_VELOCITY: f32 = 0.01;
const DEFAULT_SPRING_STIFFNESS: f32 = 240.0;
const DEFAULT_SPRING_DAMPING: f32 = 24.0;
const DEFAULT_SPRING_MASS: f32 = 1.0;

/// Easing curves used by tweens. Progress is clamped to `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    /// Standard emphasized curve: cubic-bezier(0.2, 0, 0, 1).
    Standard,
    /// Ease-out cubic.
    Decelerate,
    /// Ease-in cubic.
    Accelerate,
    /// Custom cubic-bezier control points.
    CubicBezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
}

impl Easing {
    /// Samples the curve at progress `t`. Non-finite progress starts at zero.
    pub fn sample(self, t: f32) -> f32 {
        if !t.is_finite() {
            return 0.0;
        }
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::Standard => cubic_bezier(t, 0.2, 0.0, 0.0, 1.0),
            Easing::Decelerate => 1.0 - (1.0 - t).powi(3),
            Easing::Accelerate => t.powi(3),
            Easing::CubicBezier { x1, y1, x2, y2 } => cubic_bezier(t, x1, y1, x2, y2),
        }
    }
}

/// One scalar tween between two values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    from: f32,
    to: f32,
    start_ms: u64,
    duration_ms: u32,
    easing: Easing,
}

impl Tween {
    /// Creates a tween starting at `start_ms`. Non-finite endpoints become zero.
    pub fn new(from: f32, to: f32, start_ms: u64, duration_ms: u32, easing: Easing) -> Self {
        Self {
            from: finite_or_zero(from),
            to: finite_or_zero(to),
            start_ms,
            duration_ms,
            easing,
        }
    }

    pub fn from(&self) -> f32 {
        self.from
    }

    pub fn to(&self) -> f32 {
        self.to
    }

    pub fn start_ms(&self) -> u64 {
        self.start_ms
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    pub fn easing(&self) -> Easing {
        self.easing
    }

    fn end_ms(&self) -> u64 {
        self.start_ms.saturating_add(u64::from(self.duration_ms))
    }

    /// Samples the tween. Before the start it returns `from`; at the end it
    /// returns `to` exactly so settled text and captures stay deterministic.
    pub fn sample(&self, now_ms: u64) -> f32 {
        if self.duration_ms == 0 || now_ms <= self.start_ms {
            return self.from;
        }
        if now_ms >= self.end_ms() {
            return self.to;
        }
        let elapsed = now_ms - self.start_ms;
        let progress = elapsed as f32 / self.duration_ms as f32;
        lerp(self.from, self.to, self.easing.sample(progress))
    }

    /// Samples with reduced motion collapsing straight to the final value.
    pub fn sample_with_reduced(&self, reduced: bool, now_ms: u64) -> f32 {
        if reduced {
            self.to
        } else {
            self.sample(now_ms)
        }
    }

    pub fn is_settled(&self, now_ms: u64) -> bool {
        self.duration_ms == 0 || now_ms >= self.end_ms()
    }

    pub fn is_settled_with_reduced(&self, reduced: bool, now_ms: u64) -> bool {
        reduced || self.is_settled(now_ms)
    }

    /// Starts a new segment from the current sampled value without a jump.
    pub fn retarget(&mut self, to: f32, now_ms: u64) -> f32 {
        let current = self.sample(now_ms);
        if !to.is_finite() {
            return current;
        }
        self.from = current;
        self.to = to;
        self.start_ms = now_ms;
        current
    }

    /// Retargets and replaces duration and easing for the new segment.
    pub fn retarget_with(&mut self, to: f32, now_ms: u64, duration_ms: u32, easing: Easing) -> f32 {
        let current = self.retarget(to, now_ms);
        if to.is_finite() {
            self.duration_ms = duration_ms;
            self.easing = easing;
        }
        current
    }
}

/// Damped spring for interactive parts such as thumbs and pill indicators.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    stiffness: f32,
    damping: f32,
    mass: f32,
    value: f32,
    velocity: f32,
    target: f32,
    settled: bool,
}

impl Spring {
    /// Creates a spring resting at `initial`.
    pub fn new(stiffness: f32, damping: f32, mass: f32, initial: f32) -> Self {
        let stiffness = finite_positive_or(stiffness, DEFAULT_SPRING_STIFFNESS);
        let damping = finite_non_negative_or(damping, DEFAULT_SPRING_DAMPING);
        let mass = finite_positive_or(mass, DEFAULT_SPRING_MASS);
        let value = finite_or_zero(initial);
        Self {
            stiffness,
            damping,
            mass,
            value,
            velocity: 0.0,
            target: value,
            settled: true,
        }
    }

    /// Creates a spring with the app's default near-critical parameters.
    pub fn with_default(initial: f32) -> Self {
        Self::new(
            DEFAULT_SPRING_STIFFNESS,
            DEFAULT_SPRING_DAMPING,
            DEFAULT_SPRING_MASS,
            initial,
        )
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Sets a new target; the next step starts moving toward it.
    pub fn set_target(&mut self, target: f32) {
        if !target.is_finite() {
            return;
        }
        if target != self.target {
            self.target = target;
            self.settled = false;
        }
    }

    /// Snaps to a value, used for initialization and reduced motion.
    pub fn snap(&mut self, value: f32) {
        let value = finite_or_zero(value);
        self.value = value;
        self.velocity = 0.0;
        self.target = value;
        self.settled = true;
    }

    /// Advances by `dt_ms` toward `target` and returns the sampled value.
    ///
    /// Frame gaps are clamped and split into small substeps so a suspended
    /// window cannot explode the integration.
    pub fn step(&mut self, dt_ms: f32, target: f32) -> f32 {
        self.set_target(target);
        if self.settled {
            return self.value;
        }
        if !dt_ms.is_finite() || dt_ms <= 0.0 {
            return self.value;
        }
        let dt = dt_ms.min(MAX_FRAME_MS);
        let mut remaining = dt;
        while remaining > 0.0 {
            let step_ms = remaining.min(SPRING_SUBSTEP_SECONDS * 1000.0);
            let h = step_ms / 1000.0;
            let accel = (-self.stiffness * (self.value - self.target)
                - self.damping * self.velocity)
                / self.mass;
            // Semi-implicit Euler keeps the spring stable at the chosen substep.
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= step_ms;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.snap(self.target);
        } else if (self.value - self.target).abs() <= SPRING_SETTLE_DISTANCE
            && self.velocity.abs() <= SPRING_SETTLE_VELOCITY
        {
            self.snap(self.target);
        }
        self.value
    }

    /// Steps with reduced motion collapsing straight to `target`.
    pub fn step_with_reduced(&mut self, reduced: bool, dt_ms: f32, target: f32) -> f32 {
        if reduced {
            self.snap(target);
        } else {
            self.step(dt_ms, target);
        }
        self.value
    }
}

/// Capped stagger timing for rows and cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stagger {
    step_ms: u32,
    max_total_ms: u32,
}

impl Stagger {
    pub fn new(step_ms: u32, max_total_ms: u32) -> Self {
        Self {
            step_ms,
            max_total_ms,
        }
    }

    pub fn step_ms(&self) -> u32 {
        self.step_ms
    }

    pub fn max_total_ms(&self) -> u32 {
        self.max_total_ms
    }

    /// Delay for `index`, clamped so any item count finishes within the cap.
    pub fn delay_ms(&self, index: usize) -> u32 {
        stagger_delay_ms(index, self.step_ms, self.max_total_ms)
    }
}

/// Per-item delay clamped to `max_total_ms`, safe against overflow.
pub fn stagger_delay_ms(index: usize, step_ms: u32, max_total_ms: u32) -> u32 {
    let delay = (index as u64).saturating_mul(u64::from(step_ms));
    delay.min(u64::from(max_total_ms)) as u32
}

/// A small named collection of scalar tweens for one surface.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    tracks: Vec<(&'static str, Tween)>,
}

impl Timeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn track(&self, name: &str) -> Option<&Tween> {
        self.tracks
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, tween)| tween)
    }

    /// Places a channel at a settled value immediately.
    pub fn set(&mut self, name: &'static str, value: f32) {
        let value = finite_or_zero(value);
        let tween = Tween::new(value, value, 0, 0, Easing::Linear);
        match self.tracks.iter_mut().find(|(key, _)| *key == name) {
            Some((_, existing)) => *existing = tween,
            None => self.tracks.push((name, tween)),
        }
    }

    /// Moves a channel to `to`, starting from its current sampled value when it
    /// already exists. Unknown channels start settled at `to`.
    pub fn retarget(
        &mut self,
        name: &'static str,
        to: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        let to = finite_or_zero(to);
        if let Some((_, tween)) = self.tracks.iter_mut().find(|(key, _)| *key == name) {
            tween.retarget_with(to, now_ms, duration_ms, easing)
        } else {
            self.tracks
                .push((name, Tween::new(to, to, now_ms, 0, easing)));
            to
        }
    }

    pub fn sample(&self, name: &str, now_ms: u64) -> Option<f32> {
        self.track(name).map(|tween| tween.sample(now_ms))
    }

    pub fn sample_with_reduced(&self, name: &str, reduced: bool, now_ms: u64) -> Option<f32> {
        self.track(name)
            .map(|tween| tween.sample_with_reduced(reduced, now_ms))
    }

    pub fn is_settled(&self, name: &str, now_ms: u64) -> bool {
        self.track(name)
            .map(|tween| tween.is_settled(now_ms))
            .unwrap_or(true)
    }

    pub fn all_settled(&self, now_ms: u64) -> bool {
        self.tracks
            .iter()
            .all(|(_, tween)| tween.is_settled(now_ms))
    }

    pub fn all_settled_with_reduced(&self, reduced: bool, now_ms: u64) -> bool {
        reduced
            || self
                .tracks
                .iter()
                .all(|(_, tween)| tween.is_settled(now_ms))
    }

    /// Same as [`Self::all_settled_with_reduced`] while ignoring one channel
    /// whose lifecycle is driven by an external timer, such as `VALUE`.
    pub fn all_settled_except_with_reduced(
        &self,
        reduced: bool,
        now_ms: u64,
        skip: &str,
    ) -> bool {
        reduced
            || self
                .tracks
                .iter()
                .filter(|(key, _)| *key != skip)
                .all(|(_, tween)| tween.is_settled(now_ms))
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }
}

/// Linear interpolation helper without clamping, so curves may overshoot.
pub fn lerp(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn finite_positive_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

fn finite_non_negative_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        fallback
    }
}

fn cubic_bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let x1 = finite_or_zero(x1).clamp(0.0, 1.0);
    let x2 = finite_or_zero(x2).clamp(0.0, 1.0);
    let y1 = finite_or_zero(y1);
    let y2 = finite_or_zero(y2);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }

    let mut low = 0.0_f32;
    let mut high = 1.0_f32;
    let mut s = t;
    for _ in 0..32 {
        let x = bezier_axis(s, x1, x2);
        let error = x - t;
        if error.abs() <= 1e-7 {
            break;
        }
        if error < 0.0 {
            low = s;
        } else {
            high = s;
        }
        // Newton converges quickly; the bracket fallback handles flat
        // tangents where the derivative is near zero.
        let dx = bezier_derivative(s, x1, x2);
        let next = if dx.abs() > 1e-6 {
            s - error / dx
        } else {
            f32::NAN
        };
        s = if next.is_finite() && next > low && next < high {
            next
        } else {
            (low + high) * 0.5
        };
    }
    bezier_axis(s, y1, y2)
}

fn bezier_axis(s: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - s;
    3.0 * inv * inv * s * p1 + 3.0 * inv * s * s * p2 + s * s * s
}

fn bezier_derivative(s: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - s;
    3.0 * inv * inv * p1 + 6.0 * inv * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_and_clamping() {
        for easing in [
            Easing::Linear,
            Easing::Standard,
            Easing::Decelerate,
            Easing::Accelerate,
            Easing::CubicBezier {
                x1: 0.3,
                y1: 0.0,
                x2: 0.7,
                y2: 1.0,
            },
        ] {
            assert_eq!(easing.sample(-1.0), 0.0);
            assert_eq!(easing.sample(0.0), 0.0);
            assert_eq!(easing.sample(1.0), 1.0);
            assert_eq!(easing.sample(2.0), 1.0);
            assert_eq!(easing.sample(f32::NAN), 0.0);
        }
    }

    #[test]
    fn standard_curve_matches_known_shape_and_is_monotonic() {
        let curve = Easing::Standard;
        let middle = curve.sample(0.5);
        assert!((middle - 0.875).abs() < 0.02, "middle {middle}");
        let mut previous = 0.0;
        for step in 0..=1000 {
            let value = curve.sample(step as f32 / 1000.0);
            assert!(
                value >= previous - 1e-6,
                "dipped at {step}: {value} < {previous}"
            );
            assert!((0.0..=1.0).contains(&value));
            previous = value;
        }
        assert!(curve.sample(0.25) > 0.25);
        assert!(curve.sample(0.75) > 0.75);
    }

    #[test]
    fn cubic_bezier_handles_vertical_tangents_and_out_of_range_x() {
        let vertical = Easing::CubicBezier {
            x1: 0.0,
            y1: 0.0,
            x2: 0.0,
            y2: 1.0,
        };
        let middle = vertical.sample(0.5);
        assert!(middle.is_finite());
        assert!(middle > 0.0 && middle < 1.0);

        let eased = Easing::CubicBezier {
            x1: -2.0,
            y1: 0.0,
            x2: 5.0,
            y2: 1.0,
        };
        for step in 0..=100 {
            let value = eased.sample(step as f32 / 100.0);
            assert!(value.is_finite());
            assert!((0.0..=1.0).contains(&value));
        }
        assert_eq!(eased.sample(0.0), 0.0);
        assert_eq!(eased.sample(1.0), 1.0);
    }

    #[test]
    fn decelerate_and_accelerate_are_cubic_shapes() {
        assert!((Easing::Decelerate.sample(0.5) - 0.875).abs() < 1e-6);
        assert!((Easing::Accelerate.sample(0.5) - 0.125).abs() < 1e-6);
        assert!((Easing::Linear.sample(0.37) - 0.37).abs() < 1e-6);
    }

    #[test]
    fn tween_samples_before_at_and_after_duration() {
        let tween = Tween::new(10.0, 20.0, 1000, 200, Easing::Linear);
        assert_eq!(tween.sample(999), 10.0);
        assert_eq!(tween.sample(1000), 10.0);
        assert!((tween.sample(1100) - 15.0).abs() < 1e-5);
        assert_eq!(tween.sample(1200), 20.0);
        assert_eq!(tween.sample(5000), 20.0);
        assert!(!tween.is_settled(1199));
        assert!(tween.is_settled(1200));
    }

    #[test]
    fn tween_zero_duration_is_settled_at_start() {
        let tween = Tween::new(3.0, 9.0, 50, 0, Easing::Standard);
        assert!(tween.is_settled(0));
        assert_eq!(tween.sample(0), 3.0);
        assert_eq!(tween.sample(50), 3.0);
    }

    #[test]
    fn tween_start_overflow_stays_settled() {
        let tween = Tween::new(1.0, 2.0, u64::MAX - 5, 50, Easing::Linear);
        assert_eq!(tween.sample(u64::MAX), tween.sample(u64::MAX));
        assert!(tween.sample(u64::MAX).is_finite());
        assert!(tween.is_settled(u64::MAX));
    }

    #[test]
    fn tween_retarget_starts_from_current_value() {
        let mut tween = Tween::new(0.0, 100.0, 0, 100, Easing::Linear);
        let before = tween.sample(50);
        let returned = tween.retarget(200.0, 50);
        assert_eq!(before, 50.0);
        assert_eq!(returned, 50.0);
        assert_eq!(tween.sample(50), 50.0);
        assert!((tween.sample(100) - 125.0).abs() < 1e-5);
        assert_eq!(tween.sample(150), 200.0);
    }

    #[test]
    fn tween_retarget_with_changes_duration_and_easing() {
        let mut tween = Tween::new(0.0, 1.0, 0, 1000, Easing::Linear);
        let before = tween.sample(500);
        assert_eq!(before, 0.5);
        tween.retarget_with(4.0, 500, 100, Easing::Linear);
        assert_eq!(tween.sample(500), before);
        let value = tween.sample(550);
        assert!((value - 2.25).abs() < 1e-4, "value {value}");
        assert_eq!(tween.duration_ms(), 100);
        assert_eq!(tween.easing(), Easing::Linear);
    }

    #[test]
    fn tween_retarget_ignores_non_finite_target() {
        let mut tween = Tween::new(0.0, 1.0, 0, 100, Easing::Linear);
        let current = tween.sample(25);
        let returned = tween.retarget(f32::NAN, 25);
        assert_eq!(returned, current);
        assert_eq!(tween.to(), 1.0);
        assert_eq!(tween.sample(100), 1.0);
    }

    #[test]
    fn tween_reduced_motion_collapses_to_final() {
        let tween = Tween::new(0.0, 8.0, 100, 320, Easing::Standard);
        assert_eq!(tween.sample_with_reduced(true, 100), 8.0);
        assert_eq!(tween.sample_with_reduced(true, 0), 8.0);
        assert!(tween.is_settled_with_reduced(true, 0));
        assert_eq!(tween.sample_with_reduced(false, 100), 0.0);
        assert!(!tween.is_settled_with_reduced(false, 100));
    }

    #[test]
    fn non_finite_tween_endpoints_become_zero() {
        let tween = Tween::new(f32::NAN, f32::INFINITY, 0, 10, Easing::Linear);
        assert_eq!(tween.from(), 0.0);
        assert_eq!(tween.to(), 0.0);
        assert_eq!(tween.sample(5), 0.0);
    }

    #[test]
    fn spring_starts_settled_at_initial_value() {
        let mut spring = Spring::with_default(5.0);
        assert!(spring.is_settled());
        assert_eq!(spring.value(), 5.0);
        assert_eq!(spring.step(16.0, 5.0), 5.0);
        assert!(spring.is_settled());
    }

    #[test]
    fn spring_reaches_target_and_stays_settled_at_60hz() {
        let mut spring = Spring::with_default(0.0);
        spring.set_target(1.0);
        assert!(!spring.is_settled());
        let mut settled_at = None;
        for frame in 1..=300 {
            let value = spring.step(16.0, 1.0);
            assert!(value.is_finite());
            assert!(
                value >= -0.2 && value <= 1.2,
                "overshoot at frame {frame}: {value}"
            );
            if spring.is_settled() && settled_at.is_none() {
                settled_at = Some(frame);
                assert_eq!(value, 1.0);
            }
        }
        assert!(settled_at.is_some(), "spring did not settle");
        assert_eq!(spring.value(), 1.0);
        assert_eq!(spring.velocity(), 0.0);
        let settled = spring.value();
        assert_eq!(spring.step(16.0, 1.0), settled);
    }

    #[test]
    fn spring_survives_large_gaps_and_bad_dt() {
        let mut spring = Spring::with_default(0.0);
        let after_gap = spring.step(60_000.0, 1.0);
        assert!(after_gap.is_finite());
        assert!(after_gap.abs() < 10.0);

        let mut spring = Spring::with_default(0.25);
        let before = spring.value();
        assert_eq!(spring.step(0.0, 1.0), before);
        assert_eq!(spring.step(-16.0, 1.0), before);
        assert_eq!(spring.step(f32::NAN, 1.0), before);
        assert_eq!(spring.step(f32::INFINITY, 1.0), before);
        assert!(spring.value().is_finite());
    }

    #[test]
    fn spring_retargets_smoothly_and_settles() {
        let mut spring = Spring::with_default(0.0);
        spring.step(50.0, 1.0);
        let midway = spring.value();
        assert!(midway > 0.0 && midway < 1.0);
        spring.set_target(0.25);
        let next = spring.step(16.0, 0.25);
        assert!((next - midway).abs() < 0.2);
        for _ in 0..300 {
            spring.step(16.0, 0.25);
        }
        assert!(spring.is_settled());
        assert_eq!(spring.value(), 0.25);
        assert_eq!(spring.target(), 0.25);
    }

    #[test]
    fn spring_sanitizes_parameters_and_reduced_motion() {
        let spring = Spring::new(f32::NAN, -5.0, 0.0, f32::INFINITY);
        assert_eq!(spring.value(), 0.0);
        assert!(spring.is_settled());

        let mut spring = Spring::with_default(0.0);
        let value = spring.step_with_reduced(true, 16.0, 1.0);
        assert_eq!(value, 1.0);
        assert!(spring.is_settled());
        assert_eq!(spring.velocity(), 0.0);
    }

    #[test]
    fn stagger_caps_total_delay_and_avoids_overflow() {
        let stagger = Stagger::new(25, 320);
        assert_eq!(stagger.delay_ms(0), 0);
        assert_eq!(stagger.delay_ms(1), 25);
        assert_eq!(stagger.delay_ms(12), 300);
        assert_eq!(stagger.delay_ms(13), 320);
        assert_eq!(stagger.delay_ms(10_000), 320);
        assert_eq!(stagger_delay_ms(usize::MAX, 25, 320), 320);
        assert_eq!(Stagger::new(5, 0).delay_ms(3), 0);
    }

    #[test]
    fn timeline_starts_unknown_channels_settled() {
        let mut timeline = Timeline::new();
        assert!(timeline.is_empty());
        assert!(timeline.all_settled(0));
        assert_eq!(timeline.sample("missing", 0), None);
        assert_eq!(
            timeline.retarget("opacity", 1.0, 10, 100, Easing::Linear),
            1.0
        );
        assert_eq!(timeline.len(), 1);
        assert!(timeline.is_settled("opacity", 10));
        assert_eq!(timeline.sample("opacity", 10), Some(1.0));
    }

    #[test]
    fn timeline_retargets_from_current_value_and_tracks_settling() {
        let mut timeline = Timeline::new();
        timeline.set("progress", 0.0);
        timeline.retarget("progress", 1.0, 100, 200, Easing::Linear);
        let mid = timeline.sample("progress", 200).unwrap();
        assert_eq!(mid, 0.5);
        assert!(!timeline.all_settled(200));
        timeline.retarget("progress", 0.0, 200, 100, Easing::Linear);
        assert_eq!(timeline.sample("progress", 200), Some(0.5));
        assert!((timeline.sample("progress", 250).unwrap() - 0.25).abs() < 1e-5);
        assert!(timeline.all_settled(300));
        assert_eq!(timeline.sample("progress", 400), Some(0.0));
    }

    #[test]
    fn timeline_reduced_motion_reports_final_and_settled() {
        let mut timeline = Timeline::new();
        timeline.set("panel", 0.0);
        timeline.retarget("panel", 6.0, 0, 320, Easing::Standard);
        assert_eq!(timeline.sample_with_reduced("panel", true, 0), Some(6.0));
        assert!(timeline.all_settled_with_reduced(true, 0));
        assert!(!timeline.all_settled_with_reduced(false, 0));
        let mid = timeline.sample_with_reduced("panel", false, 160).unwrap();
        assert!(mid > 0.0 && mid < 6.0, "mid {mid}");
        assert!(timeline.all_settled_with_reduced(false, 320));
        assert_eq!(timeline.sample_with_reduced("panel", false, 320), Some(6.0));
    }

    #[test]
    fn timeline_set_and_clear_leave_no_stale_tracks() {
        let mut timeline = Timeline::new();
        timeline.retarget("a", 1.0, 0, 100, Easing::Linear);
        timeline.set("a", 0.25);
        assert!(timeline.is_settled("a", 0));
        assert_eq!(timeline.sample("a", 50), Some(0.25));
        timeline.clear();
        assert!(timeline.is_empty());
        assert_eq!(timeline.sample("a", 50), None);
    }
}
