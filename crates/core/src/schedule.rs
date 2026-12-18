//! Pure scheduled-cleanup rules: schedule definitions, validation, trigger eligibility and
//! protected-process filtering. No OS task registration or background work happens here;
//! the app and platform layers use these decisions.

use std::fmt;

use crate::operations::{MemoryOperation, MemoryOperationCatalog};

/// What causes a schedule to become eligible to run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScheduleTrigger {
    /// Eligible only for a sign-in launch evaluation.
    SignIn,
    /// Eligible when at least this many minutes have passed since the last run, or on the
    /// first evaluation when no run is recorded.
    Interval { minutes: u32 },
    /// Eligible when current memory use is at or above this percent.
    LowMemory { threshold_percent: f32 },
}

/// One named cleanup schedule. New schedules are disabled by default.
#[derive(Debug, Clone, PartialEq)]
pub struct CleanupSchedule {
    pub id: String,
    pub name: String,
    pub operations: Vec<MemoryOperation>,
    pub trigger: ScheduleTrigger,
    pub enabled: bool,
    pub protected_process_names: Vec<String>,
    pub cooldown_minutes: u32,
    pub last_run_ms: Option<u64>,
}

impl CleanupSchedule {
    /// Creates a disabled schedule with no protected names, no cooldown and no recorded run.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        trigger: ScheduleTrigger,
        operations: Vec<MemoryOperation>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            operations,
            trigger,
            enabled: false,
            protected_process_names: Vec::new(),
            cooldown_minutes: 0,
            last_run_ms: None,
        }
    }

    /// Rejects a schedule that could not run safely or meaningfully.
    pub fn validate(&self) -> Result<(), ScheduleValidationError> {
        if self.id.trim().is_empty() {
            return Err(ScheduleValidationError::EmptyId);
        }
        if self.name.trim().is_empty() {
            return Err(ScheduleValidationError::EmptyName);
        }
        if self.operations.is_empty() {
            return Err(ScheduleValidationError::EmptyOperations);
        }

        match self.trigger {
            ScheduleTrigger::SignIn => {}
            ScheduleTrigger::Interval { minutes } => {
                if minutes == 0 {
                    return Err(ScheduleValidationError::ZeroInterval);
                }
            }
            ScheduleTrigger::LowMemory { threshold_percent } => {
                if !threshold_percent.is_finite()
                    || threshold_percent <= 0.0
                    || threshold_percent > 100.0
                {
                    return Err(ScheduleValidationError::InvalidThreshold);
                }
            }
        }

        Ok(())
    }
}

impl Default for CleanupSchedule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            operations: Vec::new(),
            trigger: ScheduleTrigger::SignIn,
            enabled: false,
            protected_process_names: Vec::new(),
            cooldown_minutes: 0,
            last_run_ms: None,
        }
    }
}

/// Why a schedule definition was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleValidationError {
    EmptyId,
    EmptyName,
    EmptyOperations,
    ZeroInterval,
    InvalidThreshold,
}

impl fmt::Display for ScheduleValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScheduleValidationError::EmptyId => {
                formatter.write_str("A cleanup schedule needs an id.")
            }
            ScheduleValidationError::EmptyName => {
                formatter.write_str("A cleanup schedule needs a name.")
            }
            ScheduleValidationError::EmptyOperations => {
                formatter.write_str("Select at least one operation for the schedule.")
            }
            ScheduleValidationError::ZeroInterval => {
                formatter.write_str("The interval must be at least one minute.")
            }
            ScheduleValidationError::InvalidThreshold => {
                formatter.write_str("The memory threshold must be between 0 and 100 percent.")
            }
        }
    }
}

impl std::error::Error for ScheduleValidationError {}

/// What the app should run when a schedule is due.
#[derive(Debug, Clone, PartialEq)]
pub struct RunPlan {
    pub schedule_id: String,
    pub schedule_name: String,
    /// Chosen operations in execution order, with duplicates removed.
    pub operations: Vec<MemoryOperation>,
    pub protected_process_names: Vec<String>,
    pub trigger: ScheduleTrigger,
}

/// Decides whether a schedule is due at `now_ms` and, if so, what to run.
///
/// A disabled or invalid schedule is never due. The cooldown from `last_run_ms` applies to
/// every trigger. `sign_in_launch` is true only for a launch evaluation; `None` or a
/// non-finite memory reading never satisfies the low-memory trigger.
pub fn due(
    schedule: &CleanupSchedule,
    now_ms: u64,
    sign_in_launch: bool,
    current_memory_percent: Option<f32>,
) -> Option<RunPlan> {
    if !schedule.enabled || schedule.validate().is_err() {
        return None;
    }

    if let Some(last) = schedule.last_run_ms {
        let cooldown_ms = u64::from(schedule.cooldown_minutes).saturating_mul(60_000);
        if now_ms < last.saturating_add(cooldown_ms) {
            return None;
        }
    }

    let trigger_due = match schedule.trigger {
        ScheduleTrigger::SignIn => sign_in_launch,
        ScheduleTrigger::Interval { minutes } => {
            let interval_ms = u64::from(minutes).saturating_mul(60_000);
            match schedule.last_run_ms {
                None => true,
                Some(last) => now_ms >= last.saturating_add(interval_ms),
            }
        }
        ScheduleTrigger::LowMemory { threshold_percent } => current_memory_percent
            .is_some_and(|value| value.is_finite() && value >= threshold_percent),
    };

    if !trigger_due {
        return None;
    }

    Some(RunPlan {
        schedule_id: schedule.id.clone(),
        schedule_name: schedule.name.clone(),
        operations: MemoryOperationCatalog::in_execution_order(&schedule.operations),
        protected_process_names: schedule.protected_process_names.clone(),
        trigger: schedule.trigger,
    })
}

/// Whether a process name matches the protected list, ignoring case and surrounding spaces.
/// Blank names and blank entries never match.
pub fn is_protected(name: &str, protected: &[impl AsRef<str>]) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    protected.iter().any(|entry| {
        let entry = entry.as_ref().trim();
        !entry.is_empty() && entry.eq_ignore_ascii_case(trimmed)
    })
}

/// Keeps the names that are not protected, in input order. Matching is case-insensitive
/// after trimming; duplicates in the input or the protected list are preserved or harmless.
pub fn filter_protected<'a, N, P>(names: &'a [N], protected: &[P]) -> Vec<&'a str>
where
    N: AsRef<str>,
    P: AsRef<str>,
{
    names
        .iter()
        .map(|name| name.as_ref())
        .filter(|name| !is_protected(name, protected))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_schedule(trigger: ScheduleTrigger) -> CleanupSchedule {
        let mut schedule = CleanupSchedule::new(
            "schedule-1",
            "Cleanup",
            trigger,
            vec![MemoryOperation::LowPriorityStandbyList],
        );
        schedule.enabled = true;
        schedule
    }

    #[test]
    fn schedules_default_to_disabled_and_disabled_rules_are_never_due() {
        let mut schedule = CleanupSchedule::new(
            "id",
            "Name",
            ScheduleTrigger::SignIn,
            vec![MemoryOperation::StandbyList],
        );
        assert!(!schedule.enabled);
        assert!(due(&schedule, 0, true, Some(100.0)).is_none());
        assert!(!CleanupSchedule::default().enabled);

        schedule.enabled = true;
        assert!(due(&schedule, 0, true, Some(100.0)).is_some());
    }

    #[test]
    fn sign_in_trigger_is_due_only_on_a_sign_in_launch() {
        let schedule = enabled_schedule(ScheduleTrigger::SignIn);
        assert!(due(&schedule, 1_000, false, Some(100.0)).is_none());

        let plan = due(&schedule, 1_000, true, Some(100.0)).unwrap();
        assert_eq!(plan.trigger, ScheduleTrigger::SignIn);
        assert_eq!(plan.schedule_id, "schedule-1");
    }

    #[test]
    fn interval_trigger_is_due_when_never_run_and_after_the_interval() {
        let mut schedule = enabled_schedule(ScheduleTrigger::Interval { minutes: 30 });
        assert!(due(&schedule, 1_000, false, None).is_some());

        schedule.last_run_ms = Some(1_000);
        assert!(due(&schedule, 1_000 + 30 * 60_000 - 1, false, None).is_none());
        assert!(due(&schedule, 1_000 + 30 * 60_000, false, None).is_some());
    }

    #[test]
    fn low_memory_trigger_fires_at_or_above_the_threshold_and_ignores_unavailable() {
        let schedule = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 80.0,
        });
        assert!(due(&schedule, 0, false, Some(79.9)).is_none());
        assert!(due(&schedule, 0, false, Some(80.0)).is_some());
        assert!(due(&schedule, 0, false, Some(95.0)).is_some());
        assert!(due(&schedule, 0, false, None).is_none());
        assert!(due(&schedule, 0, false, Some(f32::NAN)).is_none());
        assert!(due(&schedule, 0, false, Some(f32::INFINITY)).is_none());
    }

    #[test]
    fn cooldown_blocks_every_trigger_until_it_elapses() {
        let mut interval = enabled_schedule(ScheduleTrigger::Interval { minutes: 1 });
        interval.cooldown_minutes = 60;
        interval.last_run_ms = Some(0);
        assert!(due(&interval, 2 * 60_000, false, None).is_none());
        assert!(due(&interval, 60 * 60_000, false, None).is_some());

        let mut low_memory = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 80.0,
        });
        low_memory.cooldown_minutes = 10;
        low_memory.last_run_ms = Some(0);
        assert!(due(&low_memory, 5 * 60_000, false, Some(95.0)).is_none());
        assert!(due(&low_memory, 10 * 60_000, false, Some(95.0)).is_some());

        let mut sign_in = enabled_schedule(ScheduleTrigger::SignIn);
        sign_in.cooldown_minutes = 5;
        sign_in.last_run_ms = Some(1_000);
        assert!(due(&sign_in, 1_000 + 5 * 60_000 - 1, true, None).is_none());
        assert!(due(&sign_in, 1_000 + 5 * 60_000, true, None).is_some());
    }

    #[test]
    fn validation_rejects_bad_schedules() {
        let base = CleanupSchedule::new(
            "id",
            "Name",
            ScheduleTrigger::SignIn,
            vec![MemoryOperation::StandbyList],
        );
        assert_eq!(base.validate(), Ok(()));

        let mut empty_id = base.clone();
        empty_id.id = "  ".to_string();
        assert_eq!(empty_id.validate(), Err(ScheduleValidationError::EmptyId));

        let mut empty_name = base.clone();
        empty_name.name = String::new();
        assert_eq!(
            empty_name.validate(),
            Err(ScheduleValidationError::EmptyName)
        );

        let mut empty_ops = base.clone();
        empty_ops.operations.clear();
        assert_eq!(
            empty_ops.validate(),
            Err(ScheduleValidationError::EmptyOperations)
        );

        let mut zero_interval = base.clone();
        zero_interval.trigger = ScheduleTrigger::Interval { minutes: 0 };
        assert_eq!(
            zero_interval.validate(),
            Err(ScheduleValidationError::ZeroInterval)
        );

        for bad in [0.0, -5.0, 100.5, f32::NAN, f32::INFINITY] {
            let mut schedule = base.clone();
            schedule.trigger = ScheduleTrigger::LowMemory {
                threshold_percent: bad,
            };
            assert_eq!(
                schedule.validate(),
                Err(ScheduleValidationError::InvalidThreshold)
            );
        }

        let highest = CleanupSchedule {
            trigger: ScheduleTrigger::LowMemory {
                threshold_percent: 100.0,
            },
            ..base
        };
        assert_eq!(highest.validate(), Ok(()));
    }

    #[test]
    fn invalid_schedules_are_never_due() {
        let mut empty_ops = enabled_schedule(ScheduleTrigger::SignIn);
        empty_ops.operations.clear();
        assert!(due(&empty_ops, 0, true, Some(100.0)).is_none());

        let mut zero_interval = enabled_schedule(ScheduleTrigger::Interval { minutes: 0 });
        zero_interval.last_run_ms = None;
        assert!(due(&zero_interval, 0, false, None).is_none());

        let bad_threshold = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 120.0,
        });
        assert!(due(&bad_threshold, 0, false, Some(100.0)).is_none());
    }

    #[test]
    fn protected_process_filtering_is_case_insensitive_and_trimmed() {
        let names = ["chrome.exe", "Game.exe", "explorer.exe", "svchost.exe"];
        let protected = [
            " Chrome.EXE ".to_string(),
            "game.exe".to_string(),
            "game.exe".to_string(),
        ];
        assert_eq!(
            filter_protected(&names, &protected),
            vec!["explorer.exe", "svchost.exe"]
        );

        let none: [String; 0] = [];
        assert_eq!(
            filter_protected(&names, &none),
            vec!["chrome.exe", "Game.exe", "explorer.exe", "svchost.exe"]
        );
        assert_eq!(
            filter_protected(&names, &[] as &[String]),
            vec!["chrome.exe", "Game.exe", "explorer.exe", "svchost.exe"]
        );

        assert!(is_protected(" CHROME.EXE ", &["chrome.exe".to_string()]));
        assert!(!is_protected("notepad.exe", &["chrome.exe".to_string()]));
        assert!(!is_protected("notepad.exe", &[] as &[String]));
        assert!(!is_protected("", &["".to_string()]));

        let duplicates = ["a.exe", "b.exe", "a.exe"];
        assert_eq!(
            filter_protected(&duplicates, &["a.exe".to_string()]),
            vec!["b.exe"]
        );
    }

    #[test]
    fn run_plan_orders_operations_and_carries_protected_names_deterministically() {
        let mut schedule = CleanupSchedule::new(
            "nightly",
            "Nightly cleanup",
            ScheduleTrigger::Interval { minutes: 60 },
            vec![
                MemoryOperation::SystemFileCache,
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::SystemFileCache,
            ],
        );
        schedule.enabled = true;
        schedule.protected_process_names = vec!["chrome.exe".to_string()];

        let first = due(&schedule, 0, false, None).unwrap();
        assert_eq!(first.schedule_id, "nightly");
        assert_eq!(first.schedule_name, "Nightly cleanup");
        assert_eq!(
            first.operations,
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::SystemFileCache
            ]
        );
        assert_eq!(
            first.protected_process_names,
            vec!["chrome.exe".to_string()]
        );

        let second = due(&schedule, 0, false, None).unwrap();
        assert_eq!(first, second);
    }
}
