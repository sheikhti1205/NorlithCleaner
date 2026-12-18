//! Pure health-alert evaluation: thresholds with hysteresis, notification cooldown, alert
//! state and quiet-mode suppression. No clock or OS state is read here; the caller supplies
//! `now_ms` and `local_minute_of_day`.
//!
//! Only real live readings alert. An input of `None`, or a non-finite value, is treated as
//! preview or unavailable: it can never raise an alert, and it resolves an active alert so a
//! stale condition is not kept on screen.

/// One condition the health alerts watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertKind {
    MemoryPressure,
    LowDisk,
    BatteryLow,
    BatteryHealth,
}

impl AlertKind {
    /// Every alert, in a stable evaluation order.
    pub const ALL: [AlertKind; 4] = [
        AlertKind::MemoryPressure,
        AlertKind::LowDisk,
        AlertKind::BatteryLow,
        AlertKind::BatteryHealth,
    ];

    /// The label shown to a person.
    pub fn name(self) -> &'static str {
        match self {
            AlertKind::MemoryPressure => "Memory pressure",
            AlertKind::LowDisk => "Low disk space",
            AlertKind::BatteryLow => "Battery low",
            AlertKind::BatteryHealth => "Battery health",
        }
    }

    /// How urgent this kind of alert is.
    pub fn severity(self) -> AlertSeverity {
        match self {
            AlertKind::MemoryPressure | AlertKind::LowDisk => AlertSeverity::Critical,
            AlertKind::BatteryLow | AlertKind::BatteryHealth => AlertSeverity::Warning,
        }
    }

    fn index(self) -> usize {
        match self {
            AlertKind::MemoryPressure => 0,
            AlertKind::LowDisk => 1,
            AlertKind::BatteryLow => 2,
            AlertKind::BatteryHealth => 3,
        }
    }
}

/// How urgent an alert is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSeverity {
    Warning,
    Critical,
}

/// A daily quiet window given as minute-of-day values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietWindow {
    /// First minute of the window, inclusive (0..1440).
    pub start_minute: u16,
    /// Minute the window ends, exclusive (0..1440).
    pub end_minute: u16,
}

impl QuietWindow {
    pub const MINUTES_PER_DAY: u16 = 1440;

    /// Whether a minute-of-day falls inside the window. A window whose end is before its
    /// start crosses midnight; a window with equal ends is empty.
    pub fn contains(&self, local_minute_of_day: u16) -> bool {
        let minute = local_minute_of_day % QuietWindow::MINUTES_PER_DAY;
        let start = self.start_minute % QuietWindow::MINUTES_PER_DAY;
        let end = self.end_minute % QuietWindow::MINUTES_PER_DAY;

        if start == end {
            false
        } else if start < end {
            (start..end).contains(&minute)
        } else {
            minute >= start || minute < end
        }
    }
}

/// Thresholds, hysteresis margins, cooldown and quiet-mode state for the evaluator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlertConfig {
    /// Memory in use raises at or above this percent.
    pub memory_used_threshold_percent: f32,
    /// Memory in use clears below `threshold - margin`.
    pub memory_used_hysteresis: f32,
    /// Free disk space raises at or below this percent.
    pub disk_free_threshold_percent: f32,
    /// Free disk space clears above `threshold + margin`.
    pub disk_free_hysteresis: f32,
    /// Battery charge raises at or below this percent.
    pub battery_low_threshold_percent: f32,
    /// Battery charge clears above `threshold + margin`.
    pub battery_low_hysteresis: f32,
    /// Battery health raises at or below this percent.
    pub battery_health_threshold_percent: f32,
    /// Battery health clears above `threshold + margin`.
    pub battery_health_hysteresis: f32,
    /// Minimum time between two tray notifications for the same alert, in milliseconds.
    pub cooldown_ms: u64,
    /// Manual quiet mode: suppresses tray notifications without changing alert state.
    pub quiet_mode: bool,
    /// Optional daily window that suppresses tray notifications.
    pub quiet_window: Option<QuietWindow>,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            memory_used_threshold_percent: 85.0,
            memory_used_hysteresis: 5.0,
            disk_free_threshold_percent: 10.0,
            disk_free_hysteresis: 3.0,
            battery_low_threshold_percent: 20.0,
            battery_low_hysteresis: 5.0,
            battery_health_threshold_percent: 80.0,
            battery_health_hysteresis: 5.0,
            cooldown_ms: 900_000,
            quiet_mode: false,
            quiet_window: None,
        }
    }
}

impl AlertConfig {
    /// Whether tray notifications are suppressed at this local minute of day.
    pub fn is_quiet_at(&self, local_minute_of_day: u16) -> bool {
        self.quiet_mode
            || self
                .quiet_window
                .is_some_and(|window| window.contains(local_minute_of_day))
    }
}

/// One evaluation's live readings. `None` means preview or unavailable and never alerts.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AlertInput {
    pub memory_used_percent: Option<f32>,
    pub disk_free_percent: Option<f32>,
    pub battery_percent: Option<f32>,
    pub battery_health_percent: Option<f32>,
}

/// Whether an alert changed state in an evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertTransition {
    Raised,
    Resolved,
}

/// One state change produced by an evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertEvent {
    pub kind: AlertKind,
    pub transition: AlertTransition,
    pub severity: AlertSeverity,
    /// True only for a raised alert that should show or refresh a tray notification. Quiet
    /// mode and cooldown clear it. Resolved events always carry false; the caller clears any
    /// notification it showed.
    pub notify: bool,
}

/// The events and active alerts after one evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertEvaluation {
    pub events: Vec<AlertEvent>,
    pub active: Vec<AlertKind>,
}

/// Stateful evaluator: tracks which alerts are active, notification cooldown timestamps and
/// the quiet suppression used on the last evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AlertState {
    active: [bool; 4],
    last_notified_ms: [Option<u64>; 4],
    last_quiet: bool,
}

impl AlertState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Active alerts, in the stable evaluation order.
    pub fn active(&self) -> Vec<AlertKind> {
        AlertKind::ALL
            .iter()
            .copied()
            .filter(|kind| self.active[kind.index()])
            .collect()
    }

    /// Whether one alert is active.
    pub fn is_active(&self, kind: AlertKind) -> bool {
        self.active[kind.index()]
    }

    /// Whether the last evaluation ran with tray notifications suppressed by quiet mode.
    pub fn quiet_suppressed(&self) -> bool {
        self.last_quiet
    }

    /// Evaluates the live readings at the supplied time and local minute of day, returning
    /// only state transitions. A steady state produces no events, so callers never receive
    /// duplicate raises. Raising starts the cooldown only when a notification is allowed.
    pub fn evaluate(
        &mut self,
        config: &AlertConfig,
        input: &AlertInput,
        now_ms: u64,
        local_minute_of_day: u16,
    ) -> AlertEvaluation {
        let quiet = config.is_quiet_at(local_minute_of_day);
        self.last_quiet = quiet;

        let mut events: Vec<AlertEvent> = Vec::new();

        for kind in AlertKind::ALL {
            let index = kind.index();
            let value = usable(value_for(kind, input));

            if self.active[index] {
                match value {
                    Some(value) if !cleared(kind, config, value) => {}
                    _ => {
                        self.active[index] = false;
                        events.push(AlertEvent {
                            kind,
                            transition: AlertTransition::Resolved,
                            severity: kind.severity(),
                            notify: false,
                        });
                    }
                }
            } else if let Some(value) = value {
                if triggered(kind, config, value) {
                    self.active[index] = true;
                    let cooldown_elapsed = match self.last_notified_ms[index] {
                        None => true,
                        Some(last) => now_ms >= last.saturating_add(config.cooldown_ms),
                    };
                    let notify = !quiet && cooldown_elapsed;
                    if notify {
                        self.last_notified_ms[index] = Some(now_ms);
                    }
                    events.push(AlertEvent {
                        kind,
                        transition: AlertTransition::Raised,
                        severity: kind.severity(),
                        notify,
                    });
                }
            }
        }

        AlertEvaluation {
            events,
            active: self.active(),
        }
    }
}

fn usable(value: Option<f32>) -> Option<f32> {
    value.filter(|value| value.is_finite())
}

fn value_for(kind: AlertKind, input: &AlertInput) -> Option<f32> {
    match kind {
        AlertKind::MemoryPressure => input.memory_used_percent,
        AlertKind::LowDisk => input.disk_free_percent,
        AlertKind::BatteryLow => input.battery_percent,
        AlertKind::BatteryHealth => input.battery_health_percent,
    }
}

fn margin(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn limits(kind: AlertKind, config: &AlertConfig) -> (f32, f32) {
    match kind {
        AlertKind::MemoryPressure => (
            config.memory_used_threshold_percent,
            margin(config.memory_used_hysteresis),
        ),
        AlertKind::LowDisk => (
            config.disk_free_threshold_percent,
            margin(config.disk_free_hysteresis),
        ),
        AlertKind::BatteryLow => (
            config.battery_low_threshold_percent,
            margin(config.battery_low_hysteresis),
        ),
        AlertKind::BatteryHealth => (
            config.battery_health_threshold_percent,
            margin(config.battery_health_hysteresis),
        ),
    }
}

/// Memory pressure is high-is-bad; disk free, battery charge and battery health are
/// low-is-bad. Threshholds are inclusive on the raise side.
fn triggered(kind: AlertKind, config: &AlertConfig, value: f32) -> bool {
    let (threshold, _) = limits(kind, config);
    if !threshold.is_finite() {
        return false;
    }
    match kind {
        AlertKind::MemoryPressure => value >= threshold,
        AlertKind::LowDisk | AlertKind::BatteryLow | AlertKind::BatteryHealth => value <= threshold,
    }
}

/// Clearing is strict beyond the hysteresis margin so a value sitting exactly on the clear
/// boundary keeps its current state and does not flap.
fn cleared(kind: AlertKind, config: &AlertConfig, value: f32) -> bool {
    let (threshold, margin) = limits(kind, config);
    if !threshold.is_finite() {
        return true;
    }
    match kind {
        AlertKind::MemoryPressure => value < threshold - margin,
        AlertKind::LowDisk | AlertKind::BatteryLow | AlertKind::BatteryHealth => {
            value > threshold + margin
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AlertConfig {
        AlertConfig {
            memory_used_threshold_percent: 85.0,
            memory_used_hysteresis: 5.0,
            disk_free_threshold_percent: 10.0,
            disk_free_hysteresis: 3.0,
            battery_low_threshold_percent: 20.0,
            battery_low_hysteresis: 5.0,
            battery_health_threshold_percent: 80.0,
            battery_health_hysteresis: 5.0,
            cooldown_ms: 60_000,
            quiet_mode: false,
            quiet_window: None,
        }
    }

    fn all_raising() -> AlertInput {
        AlertInput {
            memory_used_percent: Some(90.0),
            disk_free_percent: Some(5.0),
            battery_percent: Some(10.0),
            battery_health_percent: Some(70.0),
        }
    }

    fn all_cleared() -> AlertInput {
        AlertInput {
            memory_used_percent: Some(20.0),
            disk_free_percent: Some(90.0),
            battery_percent: Some(100.0),
            battery_health_percent: Some(100.0),
        }
    }

    #[test]
    fn thresholds_raise_and_clearing_beyond_hysteresis_resolves() {
        let cfg = config();
        let mut state = AlertState::new();

        let exact = AlertInput {
            memory_used_percent: Some(85.0),
            disk_free_percent: Some(10.9),
            battery_percent: Some(20.0),
            battery_health_percent: Some(80.0),
        };
        let raised = state.evaluate(&cfg, &exact, 0, 0);
        assert_eq!(raised.events.len(), 4);
        assert!(raised
            .events
            .iter()
            .all(|event| event.transition == AlertTransition::Raised && event.notify));
        let kinds: Vec<AlertKind> = raised.events.iter().map(|event| event.kind).collect();
        assert_eq!(kinds, AlertKind::ALL.to_vec());
        assert_eq!(raised.active, AlertKind::ALL.to_vec());

        // Inside the margins the alerts stay active and no duplicate event is emitted.
        let inside = AlertInput {
            memory_used_percent: Some(80.0),
            disk_free_percent: Some(13.0),
            battery_percent: Some(25.0),
            battery_health_percent: Some(85.0),
        };
        let steady = state.evaluate(&cfg, &inside, 1_000, 0);
        assert!(steady.events.is_empty());
        assert_eq!(steady.active, AlertKind::ALL.to_vec());

        let beyond = AlertInput {
            memory_used_percent: Some(79.99),
            disk_free_percent: Some(13.01),
            battery_percent: Some(25.01),
            battery_health_percent: Some(85.01),
        };
        let resolved = state.evaluate(&cfg, &beyond, 2_000, 0);
        assert_eq!(resolved.events.len(), 4);
        assert!(resolved
            .events
            .iter()
            .all(|event| event.transition == AlertTransition::Resolved && !event.notify));
        assert!(resolved.active.is_empty());
        assert!(state.active().is_empty());
    }

    #[test]
    fn exact_thresholds_use_the_expected_side() {
        let mut cfg = config();
        cfg.cooldown_ms = 0;
        let mut state = AlertState::new();

        let just_below_memory = AlertInput {
            memory_used_percent: Some(84.9),
            ..AlertInput::default()
        };
        assert!(state.evaluate(&cfg, &just_below_memory, 0, 0).events.is_empty());
        assert!(state.active().is_empty());

        let at_thresholds = AlertInput {
            memory_used_percent: Some(85.0),
            disk_free_percent: Some(10.0),
            battery_percent: Some(20.0),
            battery_health_percent: Some(80.0),
        };
        let raised = state.evaluate(&cfg, &at_thresholds, 10, 0);
        assert_eq!(raised.events.len(), 4);
        assert_eq!(raised.active, AlertKind::ALL.to_vec());
    }

    #[test]
    fn hysteresis_prevents_flapping_around_the_threshold() {
        let mut cfg = config();
        cfg.cooldown_ms = 0;
        let mut state = AlertState::new();
        let with_memory = |used: Option<f32>| AlertInput {
            memory_used_percent: used,
            ..AlertInput::default()
        };

        let raised = state.evaluate(&cfg, &with_memory(Some(85.0)), 0, 0);
        assert_eq!(raised.events.len(), 1);
        assert_eq!(raised.events[0].transition, AlertTransition::Raised);

        for (now, value) in [
            (1_000, 84.9),
            (2_000, 80.0),
            (3_000, 84.9),
            (4_000, 80.0),
        ] {
            let steady = state.evaluate(&cfg, &with_memory(Some(value)), now, 0);
            assert!(steady.events.is_empty());
            assert!(state.is_active(AlertKind::MemoryPressure));
        }

        let resolved = state.evaluate(&cfg, &with_memory(Some(79.99)), 5_000, 10);
        assert_eq!(resolved.events.len(), 1);
        assert_eq!(resolved.events[0].transition, AlertTransition::Resolved);
        assert!(!state.is_active(AlertKind::MemoryPressure));

        // Still below the raise threshold, so the reset does not re-raise.
        let quiet = state.evaluate(&cfg, &with_memory(Some(84.9)), 6_000, 0);
        assert!(quiet.events.is_empty());
        assert!(state.active().is_empty());
    }

    #[test]
    fn low_side_hysteresis_keeps_state_exactly_on_the_clear_boundary() {
        let mut cfg = config();
        cfg.cooldown_ms = 0;
        let mut state = AlertState::new();
        let with_disk = |free: Option<f32>| AlertInput {
            disk_free_percent: free,
            ..AlertInput::default()
        };

        let raised = state.evaluate(&cfg, &with_disk(Some(10.0)), 0, 0);
        assert_eq!(raised.events.len(), 1);
        assert!(raised.events[0].notify);

        let at_boundary = state.evaluate(&cfg, &with_disk(Some(13.0)), 1_000, 0);
        assert!(at_boundary.events.is_empty());
        assert!(state.is_active(AlertKind::LowDisk));

        let resolved = state.evaluate(&cfg, &with_disk(Some(13.01)), 2_000, 0);
        assert_eq!(resolved.events.len(), 1);
        assert_eq!(resolved.events[0].transition, AlertTransition::Resolved);
        assert!(!state.is_active(AlertKind::LowDisk));
    }

    #[test]
    fn cooldown_suppresses_repeated_notifications_until_it_elapses() {
        let cfg = config();
        let mut state = AlertState::new();
        let with_memory = |used: f32| AlertInput {
            memory_used_percent: Some(used),
            ..AlertInput::default()
        };

        let first = state.evaluate(&cfg, &with_memory(90.0), 0, 0);
        assert!(first.events[0].notify);

        let resolved = state.evaluate(&cfg, &with_memory(0.0), 10_000, 0);
        assert_eq!(resolved.events[0].transition, AlertTransition::Resolved);

        let second = state.evaluate(&cfg, &with_memory(90.0), 20_000, 0);
        assert_eq!(second.events[0].transition, AlertTransition::Raised);
        assert!(!second.events[0].notify);
        assert!(state.is_active(AlertKind::MemoryPressure));

        let resolved_again = state.evaluate(&cfg, &with_memory(0.0), 30_000, 0);
        assert_eq!(
            resolved_again.events[0].transition,
            AlertTransition::Resolved
        );

        let third = state.evaluate(&cfg, &with_memory(90.0), 60_000, 0);
        assert_eq!(third.events[0].transition, AlertTransition::Raised);
        assert!(third.events[0].notify);
    }

    #[test]
    fn steady_state_events_have_no_duplicates_and_resolve_clears_active() {
        let cfg = config();
        let mut state = AlertState::new();

        let first = state.evaluate(&cfg, &all_raising(), 0, 0);
        assert_eq!(first.events.len(), 4);

        let second = state.evaluate(&cfg, &all_raising(), 500, 0);
        assert!(second.events.is_empty());
        assert_eq!(second.active, AlertKind::ALL.to_vec());

        let resolved = state.evaluate(&cfg, &all_cleared(), 1_000, 0);
        assert_eq!(resolved.events.len(), 4);
        assert!(resolved
            .events
            .iter()
            .all(|event| event.transition == AlertTransition::Resolved));
        assert!(resolved.active.is_empty());
        assert!(state.active().is_empty());

        let still_clear = state.evaluate(&cfg, &all_cleared(), 1_500, 0);
        assert!(still_clear.events.is_empty());
        assert!(still_clear.active.is_empty());
    }

    #[test]
    fn quiet_toggle_tracks_active_alerts_but_suppresses_notifications() {
        let mut cfg = config();
        cfg.quiet_mode = true;
        let mut state = AlertState::new();
        let with_memory = |used: f32| AlertInput {
            memory_used_percent: Some(used),
            ..AlertInput::default()
        };

        let raised = state.evaluate(&cfg, &with_memory(90.0), 0, 0);
        assert_eq!(raised.events.len(), 1);
        assert_eq!(raised.events[0].transition, AlertTransition::Raised);
        assert!(!raised.events[0].notify);
        assert_eq!(state.active(), vec![AlertKind::MemoryPressure]);
        assert!(state.quiet_suppressed());

        cfg.quiet_mode = false;
        let steady = state.evaluate(&cfg, &with_memory(90.0), 1_000, 0);
        assert!(steady.events.is_empty());
        assert!(!state.quiet_suppressed());

        state.evaluate(&cfg, &with_memory(0.0), 2_000, 0);
        // The quiet raise never started the cooldown, so this notification is allowed.
        let reraised = state.evaluate(&cfg, &with_memory(90.0), 3_000, 0);
        assert_eq!(reraised.events.len(), 1);
        assert!(reraised.events[0].notify);
    }

    #[test]
    fn daily_quiet_window_handles_same_day_and_midnight_crossing() {
        let overnight = QuietWindow {
            start_minute: 22 * 60,
            end_minute: 6 * 60,
        };
        assert!(overnight.contains(22 * 60));
        assert!(overnight.contains(23 * 60 + 59));
        assert!(overnight.contains(0));
        assert!(overnight.contains(5 * 60 + 59));
        assert!(!overnight.contains(6 * 60));
        assert!(!overnight.contains(21 * 60 + 59));

        let daytime = QuietWindow {
            start_minute: 9 * 60,
            end_minute: 13 * 60,
        };
        assert!(daytime.contains(9 * 60));
        assert!(daytime.contains(12 * 60 + 59));
        assert!(!daytime.contains(13 * 60));
        assert!(!daytime.contains(8 * 60 + 59));

        let empty = QuietWindow {
            start_minute: 100,
            end_minute: 100,
        };
        assert!(!empty.contains(100));

        let mut cfg = config();
        cfg.quiet_window = Some(overnight);
        assert!(!cfg.quiet_mode);
        assert!(cfg.is_quiet_at(23 * 60));
        assert!(cfg.is_quiet_at(2 * 60));
        assert!(!cfg.is_quiet_at(12 * 60));

        let mut quiet_state = AlertState::new();
        let raised = quiet_state.evaluate(&cfg, &all_raising(), 0, 23 * 60);
        assert!(raised.events.iter().all(|event| !event.notify));
        assert!(quiet_state.quiet_suppressed());

        let mut loud_state = AlertState::new();
        let loud = loud_state.evaluate(&cfg, &all_raising(), 0, 12 * 60);
        assert!(loud.events.iter().all(|event| event.notify));
        assert!(!loud_state.quiet_suppressed());
    }

    #[test]
    fn unavailable_or_preview_input_never_alerts_and_resolves_active_state() {
        let cfg = config();
        let mut state = AlertState::new();

        let empty = state.evaluate(&cfg, &AlertInput::default(), 0, 0);
        assert!(empty.events.is_empty());
        assert!(empty.active.is_empty());

        let non_finite = AlertInput {
            memory_used_percent: Some(f32::NAN),
            disk_free_percent: Some(f32::INFINITY),
            battery_percent: Some(f32::NEG_INFINITY),
            battery_health_percent: Some(f32::NAN),
        };
        let unavailable = state.evaluate(&cfg, &non_finite, 100, 0);
        assert!(unavailable.events.is_empty());
        assert!(unavailable.active.is_empty());

        let raised = state.evaluate(&cfg, &all_raising(), 200, 0);
        assert_eq!(raised.events.len(), 4);
        assert_eq!(raised.active, AlertKind::ALL.to_vec());

        let gone = state.evaluate(&cfg, &AlertInput::default(), 300, 0);
        assert_eq!(gone.events.len(), 4);
        assert!(gone
            .events
            .iter()
            .all(|event| event.transition == AlertTransition::Resolved && !event.notify));
        assert!(gone.active.is_empty());
        assert!(state.active().is_empty());
    }

    #[test]
    fn evaluation_is_deterministic_for_the_same_inputs() {
        let cfg = config();
        let mut first = AlertState::new();
        let mut second = AlertState::new();
        let inputs = [
            (all_raising(), 0, 600),
            (all_raising(), 1_000, 600),
            (
                AlertInput {
                    memory_used_percent: Some(20.0),
                    ..all_raising()
                },
                2_000,
                600,
            ),
            (AlertInput::default(), 3_000, 600),
            (all_raising(), 4_000, 600),
            (all_raising(), 10_000, 600),
        ];

        for (input, now_ms, minute) in inputs {
            let left = first.evaluate(&cfg, &input, now_ms, minute);
            let right = second.evaluate(&cfg, &input, now_ms, minute);
            assert_eq!(left, right);
            assert_eq!(first.active(), second.active());
        }
    }
}
