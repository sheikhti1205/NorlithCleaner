//! App-side motion adapter: named channels sampled once per paint, a single
//! reduced-motion gate, and a settle query the host uses to stop its timer.

use std::ffi::c_void;

use norlith_core::motion::{Easing, Spring, Timeline};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Motion durations in milliseconds, matched to the dashboard motion tokens.
pub const DURATION_INSTANT: u32 = 0;
pub const DURATION_FAST: u32 = 90;
pub const DURATION_QUICK: u32 = 140;
pub const DURATION_STANDARD: u32 = 200;
pub const DURATION_EMPHASIZED: u32 = 320;

/// Channel names the shell animates.
pub const PAGE: &str = "page";
pub const SIDEBAR: &str = "sidebar";
pub const SEARCH: &str = "search";
pub const CARDS: &str = "cards";
pub const CHART: &str = "chart";
pub const BAR: &str = "bar";
pub const THEME: &str = "theme";
pub const DIALOG: &str = "dialog";
pub const TOAST: &str = "toast";
pub const ALERT: &str = "alert";
pub const RESULT: &str = "result";
pub const BUSY: &str = "busy";
pub const RAIL_PREVIEW: &str = "rail_preview";

/// Windows "Animation effects" setting. False means animations are off.
pub fn system_reduced_motion() -> bool {
    let mut enabled: i32 = 1;
    let query = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    query.is_ok() && enabled == 0
}

/// All animation state the shell owns. Time is passed in so captures can pin it.
pub struct MotionState {
    reduced: bool,
    timeline: Timeline,
    thumb: Spring,
    pill: Spring,
    check: Spring,
    last_tick_ms: Option<u64>,
}

impl MotionState {
    pub fn new(reduced: bool) -> Self {
        Self {
            reduced,
            timeline: Timeline::new(),
            thumb: Spring::with_default(0.0),
            pill: Spring::with_default(0.0),
            check: Spring::with_default(0.0),
            last_tick_ms: None,
        }
    }

    pub fn reduced(&self) -> bool {
        self.reduced
    }

    /// Refreshes from Windows; a change to reduced motion snaps every channel
    /// to its final value so the next paint is already settled.
    pub fn set_reduced(&mut self, reduced: bool, now_ms: u64) {
        if reduced && !self.reduced {
            self.snap_all(now_ms);
        }
        self.reduced = reduced;
    }

    pub fn refresh_reduced(&mut self, now_ms: u64) {
        self.set_reduced(system_reduced_motion(), now_ms);
    }

    /// Places a channel at a value with no motion.
    pub fn set(&mut self, name: &'static str, value: f32) {
        self.timeline.set(name, value);
    }

    /// Moves a channel to a new target from its current sampled value.
    pub fn retarget(
        &mut self,
        name: &'static str,
        to: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) {
        if self.reduced {
            self.timeline.set(name, to);
            return;
        }
        let existing = self.timeline.sample(name, now_ms);
        if existing.is_none() {
            self.timeline.set(name, 0.0);
        }
        let from = existing.unwrap_or(0.0);
        self.timeline
            .retarget(name, to, now_ms, duration_ms, easing);
        if from == to {
            self.timeline.set(name, to);
        }
    }

    /// Jumps a channel to its final value.
    pub fn snap(&mut self, name: &'static str, value: f32) {
        self.timeline.set(name, value);
    }

    pub fn sample(&self, name: &str, now_ms: u64) -> Option<f32> {
        self.timeline
            .sample_with_reduced(name, self.reduced, now_ms)
    }

    pub fn is_settled(&self, now_ms: u64) -> bool {
        self.timeline.all_settled_with_reduced(self.reduced, now_ms)
            && (self.reduced
                || (self.thumb.is_settled() && self.pill.is_settled() && self.check.is_settled()))
    }

    /// Advances the springs by the elapsed time since the last tick.
    pub fn tick(&mut self, now_ms: u64) {
        let dt = match self.last_tick_ms {
            Some(previous) if now_ms > previous => (now_ms - previous).min(100) as f32,
            _ => 0.0,
        };
        self.last_tick_ms = Some(now_ms);
        if self.reduced {
            self.snap_all(now_ms);
            return;
        }
        let thumb_target = self.thumb.target();
        let pill_target = self.pill.target();
        let check_target = self.check.target();
        if !self.thumb.is_settled() {
            self.thumb.step(dt, thumb_target);
        }
        if !self.pill.is_settled() {
            self.pill.step(dt, pill_target);
        }
        if !self.check.is_settled() {
            self.check.step(dt, check_target);
        }
    }

    pub fn snap_all(&mut self, now_ms: u64) {
        let _ = now_ms;
        for name in [
            PAGE,
            SIDEBAR,
            SEARCH,
            CARDS,
            CHART,
            BAR,
            THEME,
            DIALOG,
            TOAST,
            ALERT,
            RESULT,
            BUSY,
            RAIL_PREVIEW,
        ] {
            if let Some(value) = self.timeline.track(name).map(|tween| tween.to()) {
                self.timeline.set(name, value);
            }
        }
        let thumb = self.thumb.target();
        self.thumb.snap(thumb);
        let pill = self.pill.target();
        self.pill.snap(pill);
        let check = self.check.target();
        self.check.snap(check);
    }

    /// Switch/checkbox thumb position, 0 = off, 1 = on.
    pub fn set_thumb(&mut self, on: bool, now_ms: u64) {
        self.thumb.set_target(if on { 1.0 } else { 0.0 });
        if self.reduced {
            self.thumb.snap(self.thumb.target());
        }
        let _ = now_ms;
    }

    pub fn thumb(&self) -> f32 {
        self.thumb.value()
    }

    /// Active pill/tab indicator position, in index units.
    pub fn set_pill(&mut self, index: f32, now_ms: u64) {
        self.pill.set_target(index);
        if self.reduced {
            self.pill.snap(index);
        }
        let _ = now_ms;
    }

    pub fn pill(&self) -> f32 {
        self.pill.value()
    }

    /// Check mark stroke progress, 0 = clear, 1 = drawn.
    pub fn set_check(&mut self, on: bool, now_ms: u64) {
        self.check.set_target(if on { 1.0 } else { 0.0 });
        if self.reduced {
            self.check.snap(self.check.target());
        }
        let _ = now_ms;
    }

    pub fn check(&self) -> f32 {
        self.check.value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_retarget_from_the_current_value_without_a_jump() {
        let mut motion = MotionState::new(false);
        motion.set(PAGE, 0.0);
        motion.retarget(PAGE, 1.0, 100, 200, Easing::Linear);
        let before = motion.sample(PAGE, 150).unwrap();
        assert!((before - 0.25).abs() < 1e-4);
        motion.retarget(PAGE, 0.0, 150, 200, Easing::Linear);
        let after = motion.sample(PAGE, 150).unwrap();
        assert!((after - before).abs() < 1e-4);
    }

    #[test]
    fn reduced_motion_collapses_channels_to_final_values() {
        let mut motion = MotionState::new(true);
        motion.retarget(PAGE, 1.0, 100, 200, Easing::Standard);
        assert_eq!(motion.sample(PAGE, 0), Some(1.0));
        assert!(motion.is_settled(0));
        motion.set_thumb(true, 0);
        assert_eq!(motion.thumb(), 1.0);
        motion.set_pill(3.0, 0);
        assert_eq!(motion.pill(), 3.0);
        motion.set_check(true, 0);
        assert_eq!(motion.check(), 1.0);
    }

    #[test]
    fn settling_stops_the_timer_query() {
        let mut motion = MotionState::new(false);
        motion.retarget(PAGE, 1.0, 0, 200, Easing::Linear);
        assert!(!motion.is_settled(100));
        assert!(motion.is_settled(200));
        assert_eq!(motion.sample(PAGE, 200), Some(1.0));
    }

    #[test]
    fn switching_on_reduced_motion_snaps_in_flight_channels() {
        let mut motion = MotionState::new(false);
        motion.set(PAGE, 0.0);
        motion.retarget(PAGE, 1.0, 0, 200, Easing::Linear);
        assert!(motion.sample(PAGE, 50).unwrap() < 1.0);
        motion.set_reduced(true, 50);
        assert_eq!(motion.sample(PAGE, 50), Some(1.0));
        assert!(motion.is_settled(50));
    }

    #[test]
    fn tick_advances_springs_toward_their_target_and_then_settles() {
        let mut motion = MotionState::new(false);
        motion.set_thumb(true, 0);
        assert!(!motion.thumb().is_finite() || motion.thumb() >= 0.0);
        let mut now = 16;
        while now < 4000 && !motion.is_settled(now) {
            motion.tick(now);
            now += 16;
        }
        assert!(motion.is_settled(now), "spring did not settle");
        assert_eq!(motion.thumb(), 1.0);
    }
}
