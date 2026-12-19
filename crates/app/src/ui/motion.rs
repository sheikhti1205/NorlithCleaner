//! App-side motion adapter: named channels sampled once per paint, a single
//! reduced-motion gate, and a settle query the host uses to stop its timer.

use std::cell::RefCell;
use std::ffi::c_void;

use norlith_core::motion::{Easing, Spring, Timeline};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Motion durations in milliseconds, matched to the dashboard motion tokens.
pub const DURATION_INSTANT: u32 = 0;
pub const DURATION_FAST: u32 = 90;
pub const DURATION_QUICK: u32 = 140;
/// Window first-show duration in milliseconds.
pub const DURATION_WINDOW: u32 = 300;
/// Palette blend between themes, measured in milliseconds.
pub const DURATION_BLEND: u32 = 180;
pub const DURATION_STANDARD: u32 = 200;
pub const DURATION_EMPHASIZED: u32 = 320;

/// Window first-show rise in DIPs.
pub const WINDOW_RISE_DIP: f32 = 6.0;
/// Page transition slide in DIPs.
pub const PAGE_RISE_DIP: f32 = 8.0;

/// Channel names the shell animates.
pub const WINDOW: &str = "window";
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
pub const NUMBER: &str = "number";
pub const BUSY: &str = "busy";
pub const VALUE: &str = "value";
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

/// One sampled frame of every motion channel and spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionFrame {
    pub window: f32,
    pub page: f32,
    /// Sidebar expansion progress, `None` when no collapse has run yet.
    pub sidebar: Option<f32>,
    pub search: f32,
    pub cards: f32,
    pub chart: f32,
    pub bar: f32,
    pub theme: f32,
    pub dialog: f32,
    pub toast: f32,
    pub alert: f32,
    pub result: f32,
    pub number: f32,
    pub busy: f32,
    pub value: f32,
    pub rail_preview: f32,
    pub thumb: f32,
    pub pill: f32,
    pub check: f32,
}

impl MotionFrame {
    /// All entrance channels settled and all springs at rest.
    pub const SETTLED: Self = Self {
        window: 1.0,
        page: 1.0,
        sidebar: None,
        search: 1.0,
        cards: 1.0,
        chart: 1.0,
        bar: 1.0,
        theme: 1.0,
        dialog: 1.0,
        toast: 1.0,
        alert: 1.0,
        result: 1.0,
        number: 1.0,
        busy: 1.0,
        value: 1.0,
        rail_preview: 1.0,
        thumb: 0.0,
        pill: 0.0,
        check: 0.0,
    };

    pub fn channel(&self, name: &str) -> f32 {
        match name {
            WINDOW => self.window,
            PAGE => self.page,
            SIDEBAR => self.sidebar.unwrap_or(1.0),
            SEARCH => self.search,
            CARDS => self.cards,
            CHART => self.chart,
            BAR => self.bar,
            THEME => self.theme,
            DIALOG => self.dialog,
            TOAST => self.toast,
            ALERT => self.alert,
            RESULT => self.result,
            NUMBER => self.number,
            BUSY => self.busy,
            VALUE => self.value,
            RAIL_PREVIEW => self.rail_preview,
            _ => 1.0,
        }
    }
}

/// One keyed spring for a visible control such as a switch or pill.
struct ControlSpring {
    key: &'static str,
    spring: Spring,
}

/// One keyed Fast fade for transient overlays such as chart hover.
struct ControlFade {
    key: u64,
    from: f32,
    to: f32,
    start_ms: u64,
    duration_ms: u32,
    easing: Easing,
}

const FADE_HASH_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FADE_HASH_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fade_hash_bytes(hash: u64, bytes: &[u8]) -> u64 {
    let mut hash = hash;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FADE_HASH_PRIME);
    }
    hash
}

/// Allocation-free key for a keyed fade; implement `fmt::Write` to add text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FadeKey(u64);

impl FadeKey {
    pub fn new() -> Self {
        Self(FADE_HASH_OFFSET)
    }

    pub fn slot(prefix: &str, slot: usize) -> Self {
        let mut key = Self::new();
        let _ = std::fmt::Write::write_str(&mut key, prefix);
        key.0 = fade_hash_bytes(key.0, &slot.to_le_bytes());
        key
    }

    pub fn hash(self) -> u64 {
        self.0
    }
}

impl std::fmt::Write for FadeKey {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0 = fade_hash_bytes(self.0, text.as_bytes());
        Ok(())
    }
}

fn fade_key_str(key: &str) -> u64 {
    fade_hash_bytes(FADE_HASH_OFFSET, key.as_bytes())
}

impl ControlFade {
    fn sample(&self, now_ms: u64) -> f32 {
        if self.duration_ms == 0 || now_ms <= self.start_ms {
            return self.from;
        }
        let progress = ((now_ms - self.start_ms) as f32 / self.duration_ms as f32).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * self.easing.sample(progress)
    }

    fn is_settled(&self, now_ms: u64) -> bool {
        self.duration_ms == 0 || now_ms >= self.start_ms.saturating_add(u64::from(self.duration_ms))
    }
}

/// All animation state the shell owns. Time is passed in so captures can pin it.
pub struct MotionState {
    reduced: bool,
    timeline: Timeline,
    controls: RefCell<Vec<ControlSpring>>,
    fades: RefCell<Vec<ControlFade>>,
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
            controls: RefCell::new(Vec::new()),
            fades: RefCell::new(Vec::new()),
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

    /// Samples every channel and spring once for a paint frame.
    pub fn sample_frame(&self, now_ms: u64) -> MotionFrame {
        let channel = |name: &str| self.sample(name, now_ms).unwrap_or(1.0);
        MotionFrame {
            window: channel(WINDOW),
            page: channel(PAGE),
            sidebar: self.sample(SIDEBAR, now_ms),
            search: channel(SEARCH),
            cards: channel(CARDS),
            chart: channel(CHART),
            bar: channel(BAR),
            theme: channel(THEME),
            dialog: channel(DIALOG),
            toast: channel(TOAST),
            alert: channel(ALERT),
            result: channel(RESULT),
            number: channel(NUMBER),
            busy: channel(BUSY),
            value: channel(VALUE),
            rail_preview: channel(RAIL_PREVIEW),
            thumb: self.thumb(),
            pill: self.pill(),
            check: self.check(),
        }
    }

    /// Current spring value for one stable control key, retargeting when the
    /// control's selected state changes. First use starts settled at `target`.
    pub fn control_spring(&self, key: &'static str, target: f32, now_ms: u64) -> f32 {
        let target = if target.is_finite() { target } else { 0.0 };
        let _ = now_ms;
        let mut controls = self.controls.borrow_mut();
        if self.reduced {
            if let Some(entry) = controls.iter_mut().find(|entry| entry.key == key) {
                entry.spring.snap(target);
            } else {
                controls.push(ControlSpring {
                    key,
                    spring: Spring::with_default(target),
                });
            }
            return target;
        }
        if let Some(entry) = controls.iter_mut().find(|entry| entry.key == key) {
            entry.spring.set_target(target);
            entry.spring.value()
        } else {
            controls.push(ControlSpring {
                key,
                spring: Spring::with_default(target),
            });
            target
        }
    }

    /// Current value for one keyed Fast fade. A new key starts at zero unless
    /// its target is zero; changing target retargets from the sampled value.
    pub fn control_fade(
        &self,
        key: &'static str,
        target: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        self.control_fade_str(key, target, now_ms, duration_ms, easing)
    }

    /// Current value for one keyed Fast fade with a runtime key.
    pub fn control_fade_str(
        &self,
        key: &str,
        target: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        self.control_fade_hash(fade_key_str(key), target, now_ms, duration_ms, easing)
    }

    /// Current value for one keyed Fast fade in a named slot without allocating.
    pub fn control_fade_slot(
        &self,
        key: &str,
        slot: usize,
        target: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        self.control_fade_hash(
            FadeKey::slot(key, slot).hash(),
            target,
            now_ms,
            duration_ms,
            easing,
        )
    }

    /// Current value for one keyed Fast fade using a prebuilt allocation-free key.
    pub fn control_fade_key(
        &self,
        key: FadeKey,
        target: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        self.control_fade_hash(key.hash(), target, now_ms, duration_ms, easing)
    }

    fn control_fade_hash(
        &self,
        key: u64,
        target: f32,
        now_ms: u64,
        duration_ms: u32,
        easing: Easing,
    ) -> f32 {
        let target = if target.is_finite() { target } else { 0.0 };
        let mut fades = self.fades.borrow_mut();
        if self.reduced {
            if let Some(fade) = fades.iter_mut().find(|fade| fade.key == key) {
                fade.from = target;
                fade.to = target;
                fade.start_ms = now_ms;
                fade.duration_ms = 0;
            } else {
                fades.push(ControlFade {
                    key,
                    from: target,
                    to: target,
                    start_ms: now_ms,
                    duration_ms: 0,
                    easing,
                });
            }
            return target;
        }
        if let Some(fade) = fades.iter_mut().find(|fade| fade.key == key) {
            if (fade.to - target).abs() > f32::EPSILON {
                let current = fade.sample(now_ms);
                fade.from = current;
                fade.to = target;
                fade.start_ms = now_ms;
                fade.duration_ms = duration_ms;
                fade.easing = easing;
            }
            fade.sample(now_ms)
        } else {
            let from = 0.0;
            let settled = (target - from).abs() <= f32::EPSILON;
            fades.push(ControlFade {
                key,
                from,
                to: target,
                start_ms: now_ms,
                duration_ms: if settled { 0 } else { duration_ms },
                easing,
            });
            if settled {
                target
            } else {
                from
            }
        }
    }

    /// Samples an existing keyed fade without creating it; missing keys read 1.
    pub fn existing_fade(&self, key: &str, now_ms: u64) -> Option<f32> {
        let key = fade_key_str(key);
        self.fades
            .borrow()
            .iter()
            .find(|fade| fade.key == key)
            .map(|fade| fade.sample(now_ms))
    }

    /// Restarts a keyed Fast fade from zero to one at `now_ms`.
    pub fn kick_fade(&self, key: &'static str, now_ms: u64, duration_ms: u32, easing: Easing) {
        let key = fade_key_str(key);
        let mut fades = self.fades.borrow_mut();
        let (from, to, duration_ms) = if self.reduced {
            (1.0, 1.0, 0)
        } else {
            (0.0, 1.0, duration_ms)
        };
        if let Some(fade) = fades.iter_mut().find(|fade| fade.key == key) {
            fade.from = from;
            fade.to = to;
            fade.start_ms = now_ms;
            fade.duration_ms = duration_ms;
            fade.easing = easing;
        } else {
            fades.push(ControlFade {
                key,
                from,
                to,
                start_ms: now_ms,
                duration_ms,
                easing,
            });
        }
    }

    pub fn is_settled(&self, now_ms: u64) -> bool {
        self.timeline
            .all_settled_except_with_reduced(self.reduced, now_ms, VALUE)
            && (self.reduced
                || (self.thumb.is_settled()
                    && self.pill.is_settled()
                    && self.check.is_settled()
                    && self
                        .fades
                        .borrow()
                        .iter()
                        .all(|fade| fade.is_settled(now_ms))
                    && self
                        .controls
                        .borrow()
                        .iter()
                        .all(|entry| entry.spring.is_settled())))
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
        let mut controls = self.controls.borrow_mut();
        for entry in controls.iter_mut() {
            if !entry.spring.is_settled() {
                let target = entry.spring.target();
                entry.spring.step(dt, target);
            }
        }
    }

    pub fn snap_all(&mut self, now_ms: u64) {
        let _ = now_ms;
        for name in [
            WINDOW,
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
            NUMBER,
            BUSY,
            VALUE,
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
        for entry in self.controls.borrow_mut().iter_mut() {
            let target = entry.spring.target();
            entry.spring.snap(target);
        }
        for fade in self.fades.borrow_mut().iter_mut() {
            fade.from = fade.to;
            fade.start_ms = now_ms;
            fade.duration_ms = 0;
        }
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
    fn mid_frame_remains_unsettled_until_the_end_time() {
        let mut motion = MotionState::new(false);
        motion.set(PAGE, 0.0);
        motion.retarget(PAGE, 1.0, 0, DURATION_EMPHASIZED, Easing::Decelerate);
        let duration = u64::from(DURATION_EMPHASIZED);
        let mid = duration / 2;
        assert!(!motion.is_settled(mid));
        assert!(!motion.is_settled(duration - 1));
        let mid_value = motion.sample(PAGE, mid).unwrap();
        let settled_value = motion.sample(PAGE, duration).unwrap();
        assert!((settled_value - 1.0).abs() < 1e-6);
        assert!(
            (mid_value - settled_value).abs() > 1e-3,
            "unsettled sample {mid_value} already equals settled {settled_value}"
        );
        assert!(motion.is_settled(duration));
    }

    #[test]
    fn value_tween_channel_blends_mid_and_snaps_when_reduced() {
        let mut motion = MotionState::new(false);
        motion.set(VALUE, 0.0);
        motion.retarget(VALUE, 1.0, 0, DURATION_BLEND, Easing::Decelerate);
        let mid_ms = u64::from(DURATION_BLEND / 2);
        let mid = motion.sample(VALUE, mid_ms).unwrap();
        assert!(mid > 0.0 && mid < 1.0, "value mid frame {mid}");
        assert_eq!(motion.sample(VALUE, u64::from(DURATION_BLEND)), Some(1.0));

        let mut reduced = MotionState::new(true);
        reduced.retarget(VALUE, 1.0, 0, DURATION_BLEND, Easing::Decelerate);
        assert_eq!(reduced.sample(VALUE, 0), Some(1.0));
        assert!(reduced.is_settled(0));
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

    #[test]
    fn pinned_time_frames_cover_every_named_shell_transition() {
        // (channel, from, to, duration_ms, easing) mirror the host motion calls.
        let transitions: [(&'static str, f32, f32, u32, Easing); 19] = [
            (WINDOW, 0.0, 1.0, DURATION_WINDOW, Easing::Decelerate),
            (PAGE, 0.0, 1.0, DURATION_EMPHASIZED, Easing::Decelerate),
            (SIDEBAR, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (SIDEBAR, 1.0, 0.0, DURATION_STANDARD, Easing::Standard),
            (SEARCH, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (SEARCH, 1.0, 0.0, DURATION_STANDARD, Easing::Accelerate),
            (DIALOG, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (DIALOG, 1.0, 0.0, DURATION_STANDARD, Easing::Accelerate),
            (CHART, 0.0, 1.0, DURATION_EMPHASIZED, Easing::Decelerate),
            (BAR, 0.0, 1.0, DURATION_EMPHASIZED, Easing::Decelerate),
            (CARDS, 0.0, 1.0, DURATION_EMPHASIZED, Easing::Linear),
            (ALERT, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (RESULT, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (NUMBER, 0.0, 1.0, DURATION_EMPHASIZED, Easing::Decelerate),
            (THEME, 0.0, 1.0, DURATION_BLEND, Easing::Standard),
            (TOAST, 0.0, 1.0, DURATION_STANDARD, Easing::Standard),
            (TOAST, 1.0, 0.0, DURATION_STANDARD, Easing::Accelerate),
            (BUSY, 0.0, 1.0, DURATION_QUICK, Easing::Standard),
            (RAIL_PREVIEW, 0.0, 1.0, DURATION_QUICK, Easing::Standard),
        ];
        for (name, from, to, duration_ms, easing) in transitions {
            let start_ms = 1_000u64;
            let mid_ms = start_ms + u64::from(duration_ms) / 2;
            let end_ms = start_ms + u64::from(duration_ms);
            let label = format!("{name} {from}->{to}");

            let mut motion = MotionState::new(false);
            motion.set(name, from);
            motion.retarget(name, to, start_ms, duration_ms, easing);
            let start = motion.sample(name, start_ms).unwrap();
            let mid = motion.sample(name, mid_ms).unwrap();
            let settled = motion.sample(name, end_ms).unwrap();
            assert!((start - from).abs() < 1e-6, "{label} start frame {start}");
            let span = to - from;
            let fraction = (mid - from) / span;
            assert!(
                fraction > 0.0 && fraction < 1.0,
                "{label} mid frame {mid} is not between {from} and {to}"
            );
            assert!(
                (mid - settled).abs() > 1e-3,
                "{label} mid frame equals settled"
            );
            assert!(
                (settled - to).abs() < 1e-6,
                "{label} settled frame {settled}"
            );
            assert!(!motion.is_settled(mid_ms), "{label} still animating at mid");
            assert!(motion.is_settled(end_ms), "{label} settled at end");

            let mut reduced = MotionState::new(true);
            reduced.set(name, from);
            reduced.retarget(name, to, start_ms, duration_ms, Easing::Standard);
            for now in [0u64, start_ms, mid_ms, end_ms] {
                assert_eq!(
                    reduced.sample(name, now),
                    Some(to),
                    "{label} reduced frame at {now}"
                );
            }
            assert!(reduced.is_settled(0), "{label} reduced must be settled");
        }
    }

    #[test]
    fn rail_preview_reveal_is_pinned_and_reduced_motion_snaps() {
        let mut motion = MotionState::new(false);
        motion.set(RAIL_PREVIEW, 0.0);
        motion.retarget(RAIL_PREVIEW, 1.0, 2_000, DURATION_QUICK, Easing::Standard);
        let mid_ms = 2_000 + u64::from(DURATION_QUICK) / 2;
        let mid = motion.sample(RAIL_PREVIEW, mid_ms).unwrap();
        assert!(mid > 0.0 && mid < 1.0, "rail preview mid frame {mid}");
        assert!(!motion.is_settled(mid_ms));
        let end_ms = 2_000 + u64::from(DURATION_QUICK);
        assert_eq!(motion.sample(RAIL_PREVIEW, end_ms), Some(1.0));
        assert!(motion.is_settled(end_ms));

        let mut reduced = MotionState::new(true);
        reduced.retarget(RAIL_PREVIEW, 1.0, 2_000, DURATION_QUICK, Easing::Standard);
        assert_eq!(reduced.sample(RAIL_PREVIEW, 2_000), Some(1.0));
    }

    #[test]
    fn switch_toggle_frames_advance_and_reduced_motion_snaps_to_target() {
        let mut reduced = MotionState::new(true);
        reduced.set_thumb(false, 0);
        assert_eq!(reduced.thumb(), 0.0);
        reduced.set_thumb(true, 0);
        assert_eq!(reduced.thumb(), 1.0);
        assert!(reduced.is_settled(0));

        let mut motion = MotionState::new(false);
        motion.set_thumb(false, 0);
        assert_eq!(motion.thumb(), 0.0);
        motion.set_thumb(true, 0);
        for now in [16u64, 32, 48, 64] {
            motion.tick(now);
        }
        let mid = motion.thumb();
        assert!(mid > 0.0 && mid < 1.0, "switch thumb mid frame {mid}");
        assert!(!motion.is_settled(64));
        let mut now = 64u64;
        while now < 5_000 && !motion.is_settled(now) {
            now += 16;
            motion.tick(now);
        }
        assert!(motion.is_settled(now), "switch toggle did not settle");
        assert_eq!(motion.thumb(), 1.0);
    }

    #[test]
    fn keyed_control_springs_animate_separately_and_settle() {
        let mut motion = MotionState::new(false);
        assert_eq!(motion.control_spring("control-a", 0.0, 0), 0.0);
        assert_eq!(motion.control_spring("control-b", 1.0, 0), 1.0);
        assert_eq!(motion.control_spring("control-a", 1.0, 0), 0.0);
        let mut now = 16u64;
        while now < 5_000 && !motion.is_settled(now) {
            motion.tick(now);
            now += 16;
        }
        assert!(motion.is_settled(now));
        assert!((motion.control_spring("control-a", 1.0, now) - 1.0).abs() < 1e-3);
        assert_eq!(motion.control_spring("control-b", 1.0, now), 1.0);

        let reduced = MotionState::new(true);
        assert_eq!(reduced.control_spring("control-a", 1.0, 0), 1.0);
        assert!(reduced.is_settled(0));
    }

    #[test]
    fn hover_fade_starts_at_zero_and_reduced_motion_snaps() {
        let motion = MotionState::new(false);
        assert_eq!(
            motion.control_fade("chart-hover", 1.0, 0, 90, Easing::Decelerate),
            0.0
        );
        assert!(!motion.is_settled(0));
        let mid = motion.control_fade("chart-hover", 1.0, 45, 90, Easing::Decelerate);
        assert!(mid > 0.0 && mid < 1.0, "hover mid frame {mid}");
        assert_eq!(
            motion.control_fade("chart-hover", 1.0, 90, 90, Easing::Decelerate),
            1.0
        );
        assert!(motion.is_settled(90));

        let reduced = MotionState::new(true);
        assert_eq!(
            reduced.control_fade("chart-hover", 1.0, 0, 90, Easing::Decelerate),
            1.0
        );
        assert!(reduced.is_settled(0));
    }
}
