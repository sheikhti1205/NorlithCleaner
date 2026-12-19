//! App-side runtime for cleanup schedules.
//!
//! Pure schedule rules live in `norlith_core::schedule`; this module holds the
//! per-session state the host needs, turns settings into due cleanup plans, records
//! completed runs for persistence, and bridges Task Scheduler registration through
//! `norlith_platform::schedule`.
//!
//! The diagnostic build has no Task Scheduler bridge: availability, definition checks
//! and registration plans return an explicit unavailable reason and never register
//! anything.

#![allow(dead_code)]

use std::fmt;

use norlith_core::operations::CleanupReport;
use norlith_core::schedule::{
    due, filter_protected, is_protected, CleanupSchedule, RunPlan, ScheduleTrigger,
    ScheduleValidationError,
};
use norlith_core::settings::CleanerSettings;

#[cfg(feature = "product")]
use norlith_platform::schedule::{
    cleanup_task_name_for, schedule_launch_arguments, CleanupTaskRegistration, CleanupTaskRemoval,
    TaskSchedulerOutput,
};

/// Why a schedule operation or registration request could not be completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    UnknownSchedule(String),
    DuplicateScheduleId(String),
    InvalidSchedule(ScheduleValidationError),
    SchedulerUnavailable(String),
    TaskDefinitionRejected(String),
    TaskSchedulerFailed(String),
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScheduleError::UnknownSchedule(id) => {
                write!(formatter, "No cleanup schedule has the id \"{id}\".")
            }
            ScheduleError::DuplicateScheduleId(id) => write!(
                formatter,
                "A cleanup schedule with the id \"{id}\" already exists."
            ),
            ScheduleError::InvalidSchedule(error) => fmt::Display::fmt(error, formatter),
            ScheduleError::SchedulerUnavailable(reason) => formatter.write_str(reason),
            ScheduleError::TaskDefinitionRejected(reason) => formatter.write_str(reason),
            ScheduleError::TaskSchedulerFailed(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for ScheduleError {}

/// Whether this build can register Task Scheduler tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerAvailability {
    Available,
    Unavailable(String),
}

impl SchedulerAvailability {
    pub fn is_available(&self) -> bool {
        matches!(self, SchedulerAvailability::Available)
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            SchedulerAvailability::Available => None,
            SchedulerAvailability::Unavailable(reason) => Some(reason),
        }
    }
}

fn scheduler_unavailable_error() -> ScheduleError {
    ScheduleError::SchedulerUnavailable(
        "Task Scheduler registration is only available in the product build.".to_string(),
    )
}

/// Reports whether scheduled tasks can be registered in this build.
pub fn scheduler_availability() -> SchedulerAvailability {
    #[cfg(feature = "product")]
    {
        SchedulerAvailability::Available
    }
    #[cfg(not(feature = "product"))]
    {
        SchedulerAvailability::Unavailable(
            "Task Scheduler registration is only available in the product build.".to_string(),
        )
    }
}

/// One schedule that is due now, with everything the host needs to run it.
#[derive(Debug, Clone, PartialEq)]
pub struct DueSchedule {
    /// Core schedule output: names, trigger and operations in execution order.
    pub plan: RunPlan,
    /// Every process name the executor must skip: the schedule's names and the global
    /// protected names, trimmed and deduplicated case-insensitively.
    pub protected_process_names: Vec<String>,
}

impl DueSchedule {
    /// Keeps a candidate process list without the protected names.
    pub fn filter_process_names<'a>(&self, names: &'a [String]) -> Vec<&'a str> {
        filter_protected(names, &self.protected_process_names)
    }

    /// Builds the product memory executor with the effective protected names.
    #[cfg(feature = "product")]
    pub fn executor(&self) -> norlith_platform::memory::WindowsMemoryOperationExecutor {
        norlith_platform::memory::WindowsMemoryOperationExecutor::with_protected_process_names(
            self.protected_process_names.clone(),
        )
    }
}

/// A compact summary of one completed scheduled cleanup run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledRunSummary {
    pub total_operations: usize,
    pub succeeded_operations: usize,
    pub failed_operations: usize,
    pub available_bytes_change: i64,
}

impl ScheduledRunSummary {
    pub fn from_report(report: &CleanupReport) -> Self {
        let succeeded = report
            .outcomes
            .iter()
            .filter(|outcome| outcome.succeeded)
            .count();
        let total = report.outcomes.len();
        Self {
            total_operations: total,
            succeeded_operations: succeeded,
            failed_operations: total.saturating_sub(succeeded),
            available_bytes_change: report.available_bytes_change(),
        }
    }

    pub fn all_succeeded(&self) -> bool {
        self.failed_operations == 0
    }
}

/// Typed record of one finished scheduled run, used to update `last_run_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledRunOutcome {
    pub schedule_id: String,
    pub finished_unix_ms: u64,
    pub summary: ScheduledRunSummary,
}

impl ScheduledRunOutcome {
    pub fn from_report(
        schedule_id: impl Into<String>,
        finished_unix_ms: u64,
        report: &CleanupReport,
    ) -> Self {
        Self {
            schedule_id: schedule_id.into(),
            finished_unix_ms,
            summary: ScheduledRunSummary::from_report(report),
        }
    }

    pub fn from_summary(
        schedule_id: impl Into<String>,
        finished_unix_ms: u64,
        summary: ScheduledRunSummary,
    ) -> Self {
        Self {
            schedule_id: schedule_id.into(),
            finished_unix_ms,
            summary,
        }
    }
}

/// Per-session runtime state for scheduled cleanup.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleRuntime {
    schedules: Vec<CleanupSchedule>,
    global_protected_process_names: Vec<String>,
    sign_in_evaluated: bool,
    last_evaluation_now_ms: Option<u64>,
    last_evaluation_unix_ms: Option<u64>,
}

impl ScheduleRuntime {
    /// Builds a runtime from settings: schedules plus global protected process names.
    pub fn new(settings: &CleanerSettings) -> Self {
        Self::from_slices(&settings.schedules, &settings.protected_process_names)
    }

    pub fn from_slices(
        schedules: &[CleanupSchedule],
        global_protected_process_names: &[String],
    ) -> Self {
        Self {
            schedules: schedules.to_vec(),
            global_protected_process_names: global_protected_process_names.to_vec(),
            sign_in_evaluated: false,
            last_evaluation_now_ms: None,
            last_evaluation_unix_ms: None,
        }
    }

    pub fn schedules(&self) -> &[CleanupSchedule] {
        &self.schedules
    }

    pub fn global_protected_process_names(&self) -> &[String] {
        &self.global_protected_process_names
    }

    pub fn sign_in_evaluated(&self) -> bool {
        self.sign_in_evaluated
    }

    pub fn last_evaluation_now_ms(&self) -> Option<u64> {
        self.last_evaluation_now_ms
    }

    pub fn last_evaluation_unix_ms(&self) -> Option<u64> {
        self.last_evaluation_unix_ms
    }

    /// Evaluates every schedule for one host tick.
    ///
    /// `now_ms` is the host's monotonic tick instant for this session; `unix_ms` is the
    /// wall-clock instant in Unix milliseconds and is what persisted `last_run_ms` values
    /// are compared against. `memory_used_percent` must carry a live snapshot reading:
    /// pass `None` when memory is unavailable or only a preview exists, so a low-memory
    /// schedule never fires from a placeholder. `sign_in_trigger` marks a launch
    /// evaluation and is honored at most once per runtime for sign-in schedules.
    pub fn evaluate(
        &mut self,
        now_ms: u64,
        unix_ms: u64,
        memory_used_percent: Option<f32>,
        sign_in_trigger: bool,
    ) -> Vec<DueSchedule> {
        self.last_evaluation_now_ms = Some(now_ms);
        self.last_evaluation_unix_ms = Some(unix_ms);
        let sign_in_evaluation = sign_in_trigger && !self.sign_in_evaluated;
        if sign_in_trigger {
            self.sign_in_evaluated = true;
        }

        self.schedules
            .iter()
            .filter_map(|schedule| {
                due(schedule, unix_ms, sign_in_evaluation, memory_used_percent).map(|plan| {
                    let protected_process_names = self.effective_protected_names(&plan);
                    DueSchedule {
                        plan,
                        protected_process_names,
                    }
                })
            })
            .collect()
    }

    /// Builds the run plan for one named schedule launched by its own Task Scheduler
    /// task (`--run-schedule "<id>"`).
    ///
    /// The schedule must exist. Disabled, invalid, still-in-cooldown and not-yet-due
    /// schedules return `Ok(None)` so the launch can exit quietly without cleaning.
    /// Sign-in schedules are eligible only when `sign_in_launch` is true; interval
    /// schedules apply their persisted interval and cooldown; low-memory schedules
    /// require a live reading in `memory_used_percent`.
    pub fn launch_plan(
        &self,
        schedule_id: &str,
        unix_ms: u64,
        sign_in_launch: bool,
        memory_used_percent: Option<f32>,
    ) -> Result<Option<DueSchedule>, ScheduleError> {
        let schedule = self
            .schedules
            .iter()
            .find(|schedule| schedule.id == schedule_id)
            .ok_or_else(|| ScheduleError::UnknownSchedule(schedule_id.to_string()))?;
        Ok(
            due(schedule, unix_ms, sign_in_launch, memory_used_percent).map(|plan| {
                let protected_process_names = self.effective_protected_names(&plan);
                DueSchedule {
                    plan,
                    protected_process_names,
                }
            }),
        )
    }

    fn effective_protected_names(&self, plan: &RunPlan) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for name in plan
            .protected_process_names
            .iter()
            .chain(self.global_protected_process_names.iter())
        {
            let trimmed = name.trim();
            if trimmed.is_empty() || is_protected(trimmed, &names) {
                continue;
            }
            names.push(trimmed.to_string());
        }
        names
    }

    /// Records a completed scheduled run: updates the matching schedule's `last_run_ms`,
    /// which starts its cooldown and interval, and returns the updated schedule so the
    /// host can persist it through settings.
    pub fn record_run(
        &mut self,
        outcome: &ScheduledRunOutcome,
    ) -> Result<CleanupSchedule, ScheduleError> {
        record_run_in_schedules(&mut self.schedules, outcome)
    }

    /// Builds the Task Scheduler task definitions for the current schedules without
    /// invoking `schtasks.exe`. Enabled sign-in and interval schedules appear in
    /// `register`; disabled schedules appear in `remove`. Enabled low-memory schedules
    /// are monitored only while the program runs and have no Task Scheduler task.
    pub fn registration_plan(
        &self,
        executable_path: &str,
        user_id: &str,
    ) -> Result<RegistrationPlan, ScheduleError> {
        #[cfg(feature = "product")]
        {
            let mut register = Vec::new();
            let mut remove = Vec::new();
            for schedule in &self.schedules {
                if !schedule.enabled {
                    remove.push(ScheduleRemoval {
                        schedule_id: schedule.id.clone(),
                        task_name: cleanup_task_name_for(user_id, &schedule.id),
                    });
                    continue;
                }
                match schedule.trigger {
                    ScheduleTrigger::LowMemory { .. } => {}
                    ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. } => {
                        register.push(task_definition_for(executable_path, user_id, schedule)?);
                    }
                }
            }
            Ok(RegistrationPlan {
                executable_path: executable_path.to_string(),
                user_id: user_id.to_string(),
                register,
                remove,
            })
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = (executable_path, user_id);
            Err(scheduler_unavailable_error())
        }
    }

    /// Registers every enabled sign-in and interval schedule through Task Scheduler.
    pub fn register_enabled(
        &self,
        executable_path: &str,
        user_id: &str,
    ) -> Result<Vec<String>, ScheduleError> {
        #[cfg(feature = "product")]
        {
            let plan = self.registration_plan(executable_path, user_id)?;
            let mut names = Vec::with_capacity(plan.register.len());
            for spec in &plan.register {
                let schedule = self
                    .schedules
                    .iter()
                    .find(|schedule| schedule.id == spec.schedule_id)
                    .ok_or_else(|| ScheduleError::UnknownSchedule(spec.schedule_id.clone()))?;
                names.push(register_schedule_task(executable_path, user_id, schedule)?);
            }
            Ok(names)
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = (executable_path, user_id);
            Err(scheduler_unavailable_error())
        }
    }

    /// Registers every enabled sign-in and interval schedule through an injected runner.
    #[cfg(feature = "product")]
    pub fn register_enabled_with<F>(
        &self,
        executable_path: &str,
        user_id: &str,
        mut run: F,
    ) -> Result<Vec<String>, ScheduleError>
    where
        F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
    {
        let plan = self.registration_plan(executable_path, user_id)?;
        let mut names = Vec::with_capacity(plan.register.len());
        for spec in &plan.register {
            let schedule = self
                .schedules
                .iter()
                .find(|schedule| schedule.id == spec.schedule_id)
                .ok_or_else(|| ScheduleError::UnknownSchedule(spec.schedule_id.clone()))?;
            names.push(register_schedule_task_with(
                executable_path,
                user_id,
                schedule,
                &mut run,
            )?);
        }
        Ok(names)
    }
}

/// Updates the matching schedule's `last_run_ms` inside a slice, returning a copy.
pub fn record_run_in_schedules(
    schedules: &mut [CleanupSchedule],
    outcome: &ScheduledRunOutcome,
) -> Result<CleanupSchedule, ScheduleError> {
    let schedule = schedules
        .iter_mut()
        .find(|schedule| schedule.id == outcome.schedule_id)
        .ok_or_else(|| ScheduleError::UnknownSchedule(outcome.schedule_id.clone()))?;
    schedule.last_run_ms = Some(outcome.finished_unix_ms);
    Ok(schedule.clone())
}

/// Returns a settings copy with the matching schedule's `last_run_ms` updated.
pub fn record_run_in_settings(
    settings: &CleanerSettings,
    outcome: &ScheduledRunOutcome,
) -> Result<CleanerSettings, ScheduleError> {
    let mut next = settings.clone();
    record_run_in_schedules(&mut next.schedules, outcome)?;
    Ok(next)
}

/// A Task Scheduler definition built for one schedule without touching Task Scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleTaskSpec {
    pub schedule_id: String,
    pub task_name: String,
    pub arguments: String,
    pub definition_xml: String,
}

/// One cleanup task to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRemoval {
    pub schedule_id: String,
    pub task_name: String,
}

/// The Task Scheduler tasks to add or remove for the schedules in a runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationPlan {
    pub executable_path: String,
    pub user_id: String,
    pub register: Vec<ScheduleTaskSpec>,
    pub remove: Vec<ScheduleRemoval>,
}

/// Builds the Task Scheduler definition for one enabled sign-in or interval schedule
/// without invoking `schtasks.exe`. Disabled, invalid and low-memory schedules are
/// rejected. The diagnostic build returns `SchedulerUnavailable`.
pub fn task_definition_for(
    executable_path: &str,
    user_id: &str,
    schedule: &CleanupSchedule,
) -> Result<ScheduleTaskSpec, ScheduleError> {
    #[cfg(feature = "product")]
    {
        let registration = CleanupTaskRegistration::new(executable_path, user_id, schedule, None)
            .map_err(ScheduleError::TaskDefinitionRejected)?;

        Ok(ScheduleTaskSpec {
            schedule_id: schedule.id.clone(),
            task_name: registration.task_name().to_string(),
            arguments: schedule_launch_arguments(&schedule.id),
            definition_xml: registration.definition().to_string(),
        })
    }
    #[cfg(not(feature = "product"))]
    {
        let _ = (executable_path, user_id, schedule);
        Err(scheduler_unavailable_error())
    }
}

/// Registers one enabled sign-in or interval schedule with Task Scheduler.
pub fn register_schedule_task(
    executable_path: &str,
    user_id: &str,
    schedule: &CleanupSchedule,
) -> Result<String, ScheduleError> {
    #[cfg(feature = "product")]
    {
        let registration = CleanupTaskRegistration::new(executable_path, user_id, schedule, None)
            .map_err(ScheduleError::TaskDefinitionRejected)?;
        registration
            .register()
            .map_err(ScheduleError::TaskSchedulerFailed)?;
        Ok(registration.task_name().to_string())
    }
    #[cfg(not(feature = "product"))]
    {
        let _ = (executable_path, user_id, schedule);
        Err(scheduler_unavailable_error())
    }
}

/// Registers one schedule through an injected command runner, for tests and fixtures.
#[cfg(feature = "product")]
pub fn register_schedule_task_with<F>(
    executable_path: &str,
    user_id: &str,
    schedule: &CleanupSchedule,
    run: F,
) -> Result<String, ScheduleError>
where
    F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
{
    let registration = CleanupTaskRegistration::new(executable_path, user_id, schedule, None)
        .map_err(ScheduleError::TaskDefinitionRejected)?;
    registration
        .register_with(run)
        .map_err(ScheduleError::TaskSchedulerFailed)?;
    Ok(registration.task_name().to_string())
}

/// Removes the Task Scheduler task for one schedule id.
pub fn unregister_schedule_task(user_id: &str, schedule_id: &str) -> Result<String, ScheduleError> {
    #[cfg(feature = "product")]
    {
        let task_name = cleanup_task_name_for(user_id, schedule_id);
        norlith_platform::schedule::unregister_cleanup_task(&task_name, user_id)
            .map_err(ScheduleError::TaskSchedulerFailed)?;
        Ok(task_name)
    }
    #[cfg(not(feature = "product"))]
    {
        let _ = (user_id, schedule_id);
        Err(scheduler_unavailable_error())
    }
}

/// Removes one schedule task through an injected command runner, for tests and fixtures.
#[cfg(feature = "product")]
pub fn unregister_schedule_task_with<F>(
    user_id: &str,
    schedule_id: &str,
    run: F,
) -> Result<String, ScheduleError>
where
    F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
{
    let task_name = cleanup_task_name_for(user_id, schedule_id);
    let removal = CleanupTaskRemoval::new(&task_name, user_id)
        .map_err(ScheduleError::TaskDefinitionRejected)?;
    removal
        .unregister_with(run)
        .map_err(ScheduleError::TaskSchedulerFailed)?;
    Ok(task_name)
}

/// Validates a new schedule for the Settings builder, including a unique id.
pub fn validate_new_schedule(
    schedules: &[CleanupSchedule],
    candidate: &CleanupSchedule,
) -> Result<(), ScheduleError> {
    candidate
        .validate()
        .map_err(ScheduleError::InvalidSchedule)?;
    let duplicate = schedules.iter().any(|s| s.id == candidate.id);
    if duplicate {
        return Err(ScheduleError::DuplicateScheduleId(candidate.id.clone()));
    }
    Ok(())
}

/// Validates and appends a new schedule; new schedules stay disabled unless set.
pub fn add_schedule(
    schedules: &[CleanupSchedule],
    candidate: CleanupSchedule,
) -> Result<Vec<CleanupSchedule>, ScheduleError> {
    validate_new_schedule(schedules, &candidate)?;
    let mut next = schedules.to_vec();
    next.push(candidate);
    Ok(next)
}

/// Sets one schedule's enabled flag, validating before an enable.
pub fn set_schedule_enabled(
    schedules: &[CleanupSchedule],
    schedule_id: &str,
    enabled: bool,
) -> Result<Vec<CleanupSchedule>, ScheduleError> {
    let mut next = schedules.to_vec();
    let schedule = next
        .iter_mut()
        .find(|schedule| schedule.id == schedule_id)
        .ok_or_else(|| ScheduleError::UnknownSchedule(schedule_id.to_string()))?;
    if enabled {
        schedule
            .validate()
            .map_err(ScheduleError::InvalidSchedule)?;
    }
    schedule.enabled = enabled;
    Ok(next)
}

/// Flips one schedule's enabled flag.
pub fn toggle_schedule(
    schedules: &[CleanupSchedule],
    schedule_id: &str,
) -> Result<Vec<CleanupSchedule>, ScheduleError> {
    let current = schedules
        .iter()
        .find(|schedule| schedule.id == schedule_id)
        .ok_or_else(|| ScheduleError::UnknownSchedule(schedule_id.to_string()))?;
    set_schedule_enabled(schedules, schedule_id, !current.enabled)
}

/// Removes one schedule by id.
pub fn remove_schedule(
    schedules: &[CleanupSchedule],
    schedule_id: &str,
) -> Result<Vec<CleanupSchedule>, ScheduleError> {
    let mut next = schedules.to_vec();
    let before = next.len();
    next.retain(|schedule| schedule.id != schedule_id);
    if next.len() == before {
        return Err(ScheduleError::UnknownSchedule(schedule_id.to_string()));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use norlith_core::memory::MemorySnapshot;
    use norlith_core::operations::{MemoryOperation, OperationOutcome};
    use norlith_core::settings::{
        SettingsLoadResult, SettingsSession, SettingsStore, SettingsStoreError,
    };
    use std::time::SystemTime;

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

    fn sample_summary() -> ScheduledRunSummary {
        ScheduledRunSummary {
            total_operations: 2,
            succeeded_operations: 1,
            failed_operations: 1,
            available_bytes_change: 1024,
        }
    }

    struct MemorySettingsStore {
        settings: Mutex<CleanerSettings>,
    }

    impl MemorySettingsStore {
        fn new(settings: CleanerSettings) -> Self {
            Self {
                settings: Mutex::new(settings),
            }
        }
    }

    impl SettingsStore for MemorySettingsStore {
        fn load(&self) -> SettingsLoadResult {
            SettingsLoadResult {
                settings: self.settings.lock().unwrap().clone(),
                warning: None,
            }
        }

        fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
            *self.settings.lock().unwrap() = settings.clone();
            Ok(())
        }
    }

    #[test]
    fn disabled_schedules_are_never_due_and_new_schedules_default_off() {
        let schedule = CleanupSchedule::new(
            "new",
            "New schedule",
            ScheduleTrigger::SignIn,
            vec![MemoryOperation::StandbyList],
        );
        assert!(!schedule.enabled);

        let mut settings = CleanerSettings::default_settings();
        settings.schedules = vec![schedule];
        let mut runtime = ScheduleRuntime::new(&settings);
        assert!(runtime.evaluate(0, 1_000, Some(95.0), true).is_empty());
    }

    #[test]
    fn sign_in_trigger_fires_once_per_runtime() {
        let schedule = enabled_schedule(ScheduleTrigger::SignIn);
        let mut runtime = ScheduleRuntime::from_slices(&[schedule.clone()], &[]);
        assert!(runtime.evaluate(0, 1_000, None, false).is_empty());
        assert_eq!(runtime.evaluate(100, 1_000, None, true).len(), 1);
        assert!(runtime.evaluate(200, 1_000, None, true).is_empty());
        assert!(runtime.sign_in_evaluated());
        assert_eq!(runtime.last_evaluation_now_ms(), Some(200));
        assert_eq!(runtime.last_evaluation_unix_ms(), Some(1_000));

        let mut fresh = ScheduleRuntime::from_slices(&[schedule], &[]);
        assert_eq!(fresh.evaluate(0, 1_000, None, true).len(), 1);
    }

    #[test]
    fn interval_schedule_uses_last_run_and_cooldown() {
        let mut schedule = enabled_schedule(ScheduleTrigger::Interval { minutes: 5 });
        schedule.cooldown_minutes = 10;
        let mut runtime = ScheduleRuntime::from_slices(&[schedule], &[]);
        let start = 1_700_000_000_000;
        assert_eq!(runtime.evaluate(0, start, None, false).len(), 1);

        let outcome =
            ScheduledRunOutcome::from_summary("schedule-1", start + 10_000, sample_summary());
        let updated = runtime.record_run(&outcome).unwrap();
        assert_eq!(updated.last_run_ms, Some(start + 10_000));
        assert_eq!(runtime.schedules()[0].last_run_ms, Some(start + 10_000));

        let before_cooldown = start + 10_000 + 10 * 60_000 - 1;
        assert!(runtime
            .evaluate(20_000, before_cooldown, None, false)
            .is_empty());
        let after_cooldown = start + 10_000 + 10 * 60_000;
        assert_eq!(
            runtime.evaluate(30_000, after_cooldown, None, false).len(),
            1
        );

        let missing = ScheduledRunOutcome::from_summary("missing", 1, sample_summary());
        assert_eq!(
            runtime.record_run(&missing),
            Err(ScheduleError::UnknownSchedule("missing".to_string()))
        );
    }

    #[test]
    fn low_memory_requires_live_reading_and_respects_cooldown() {
        let mut schedule = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 80.0,
        });
        schedule.cooldown_minutes = 5;
        let mut runtime = ScheduleRuntime::from_slices(&[schedule], &[]);
        assert!(runtime.evaluate(0, 1_000, None, false).is_empty());
        assert!(runtime
            .evaluate(10, 1_000, Some(f32::NAN), false)
            .is_empty());
        assert!(runtime
            .evaluate(20, 1_000, Some(f32::INFINITY), false)
            .is_empty());
        assert!(runtime.evaluate(30, 1_000, Some(79.9), false).is_empty());
        assert_eq!(runtime.evaluate(40, 1_000, Some(80.0), false).len(), 1);

        let outcome = ScheduledRunOutcome::from_summary("schedule-1", 2_000, sample_summary());
        runtime.record_run(&outcome).unwrap();
        assert!(runtime
            .evaluate(50, 2_000 + 5 * 60_000 - 1, Some(95.0), false)
            .is_empty());
        assert_eq!(
            runtime
                .evaluate(60, 2_000 + 5 * 60_000, Some(95.0), false)
                .len(),
            1
        );
    }

    #[test]
    fn due_schedules_order_operations_and_carry_effective_protected_names() {
        let mut schedule = CleanupSchedule::new(
            "nightly",
            "Nightly",
            ScheduleTrigger::Interval { minutes: 60 },
            vec![
                MemoryOperation::SystemFileCache,
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::SystemFileCache,
            ],
        );
        schedule.enabled = true;
        let schedule_protected = vec![" chrome.exe ".to_string(), "game.exe".to_string()];
        schedule.protected_process_names = schedule_protected;
        let mut settings = CleanerSettings::default_settings();
        settings.schedules = vec![schedule];
        settings.protected_process_names = vec![
            "GAME.EXE".to_string(),
            "explorer.exe".to_string(),
            " ".to_string(),
        ];

        let mut runtime = ScheduleRuntime::new(&settings);
        let due_schedules = runtime.evaluate(1_000, 1_000, None, false);
        assert_eq!(due_schedules.len(), 1);
        let due = &due_schedules[0];
        assert_eq!(
            due.plan.operations,
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::SystemFileCache
            ]
        );
        assert_eq!(
            due.protected_process_names,
            vec![
                "chrome.exe".to_string(),
                "game.exe".to_string(),
                "explorer.exe".to_string()
            ]
        );
        assert!(norlith_platform::memory::is_protected_process_name(
            "CHROME.EXE",
            &due.protected_process_names
        ));
        assert!(norlith_platform::memory::is_protected_process_name(
            " explorer.exe ",
            &due.protected_process_names
        ));
        let candidates = [
            "chrome.exe".to_string(),
            "notepad.exe".to_string(),
            "Game.exe".to_string(),
        ];
        assert_eq!(due.filter_process_names(&candidates), vec!["notepad.exe"]);
        #[cfg(feature = "product")]
        assert_eq!(
            due.executor().protected_process_names(),
            due.protected_process_names.as_slice()
        );
    }

    #[test]
    fn run_summary_counts_report_outcomes() {
        let before = MemorySnapshot {
            total_physical_bytes: 1_000,
            available_physical_bytes: 200,
            commit_limit_bytes: 0,
            commit_charge_bytes: 0,
            captured_at: SystemTime::now(),
        };
        let after = MemorySnapshot {
            available_physical_bytes: 500,
            ..before
        };
        let report = CleanupReport {
            before,
            after,
            outcomes: vec![
                OperationOutcome::success(MemoryOperation::StandbyList),
                OperationOutcome::failure(MemoryOperation::WorkingSets, 5, "denied"),
            ],
            started_at: SystemTime::now(),
            finished_at: SystemTime::now(),
        };
        let outcome = ScheduledRunOutcome::from_report("schedule-1", 42, &report);
        assert_eq!(outcome.schedule_id, "schedule-1");
        assert_eq!(outcome.finished_unix_ms, 42);
        assert_eq!(outcome.summary.total_operations, 2);
        assert_eq!(outcome.summary.succeeded_operations, 1);
        assert_eq!(outcome.summary.failed_operations, 1);
        assert_eq!(outcome.summary.available_bytes_change, 300);
        assert!(!outcome.summary.all_succeeded());
    }

    #[test]
    fn recorded_run_persists_through_settings_session() {
        let initial_schedule = enabled_schedule(ScheduleTrigger::Interval { minutes: 30 });
        let mut initial = CleanerSettings::default_settings();
        initial.schedules = vec![initial_schedule];
        let store = Arc::new(MemorySettingsStore::new(initial));

        let session = SettingsSession::new(Box::new(Arc::clone(&store)));
        session.load();
        assert_eq!(session.current().schedules[0].last_run_ms, None);

        let outcome =
            ScheduledRunOutcome::from_summary("schedule-1", 1_700_000_000_000, sample_summary());
        session
            .change(|current| record_run_in_settings(current, &outcome).unwrap())
            .unwrap();

        let reloaded = SettingsSession::new(Box::new(Arc::clone(&store)));
        reloaded.load();
        assert_eq!(
            reloaded.current().schedules[0].last_run_ms,
            Some(1_700_000_000_000)
        );
        assert_eq!(
            reloaded.current().schedules[0],
            session.current().schedules[0]
        );
    }

    #[test]
    fn settings_builder_validates_and_updates_schedules() {
        let valid = CleanupSchedule::new(
            "nightly",
            "Nightly",
            ScheduleTrigger::Interval { minutes: 30 },
            vec![MemoryOperation::StandbyList],
        );
        assert!(!valid.enabled);
        assert_eq!(validate_new_schedule(&[], &valid), Ok(()));

        let mut empty_id = valid.clone();
        empty_id.id = " ".to_string();
        assert_eq!(
            validate_new_schedule(&[], &empty_id),
            Err(ScheduleError::InvalidSchedule(
                ScheduleValidationError::EmptyId
            ))
        );

        let mut empty_name = valid.clone();
        empty_name.name = String::new();
        assert_eq!(
            validate_new_schedule(&[], &empty_name),
            Err(ScheduleError::InvalidSchedule(
                ScheduleValidationError::EmptyName
            ))
        );

        let mut empty_ops = valid.clone();
        empty_ops.operations.clear();
        assert_eq!(
            validate_new_schedule(&[], &empty_ops),
            Err(ScheduleError::InvalidSchedule(
                ScheduleValidationError::EmptyOperations
            ))
        );

        let mut zero_interval = valid.clone();
        zero_interval.trigger = ScheduleTrigger::Interval { minutes: 0 };
        assert_eq!(
            validate_new_schedule(&[], &zero_interval),
            Err(ScheduleError::InvalidSchedule(
                ScheduleValidationError::ZeroInterval
            ))
        );

        let mut bad_threshold = valid.clone();
        bad_threshold.trigger = ScheduleTrigger::LowMemory {
            threshold_percent: 120.0,
        };
        assert_eq!(
            validate_new_schedule(&[], &bad_threshold),
            Err(ScheduleError::InvalidSchedule(
                ScheduleValidationError::InvalidThreshold
            ))
        );

        assert_eq!(
            validate_new_schedule(&[valid.clone()], &valid),
            Err(ScheduleError::DuplicateScheduleId("nightly".to_string()))
        );

        let mut schedules = add_schedule(&[], valid).unwrap();
        assert_eq!(schedules.len(), 1);
        assert!(!schedules[0].enabled);
        schedules = toggle_schedule(&schedules, "nightly").unwrap();
        assert!(schedules[0].enabled);
        schedules = toggle_schedule(&schedules, "nightly").unwrap();
        assert!(!schedules[0].enabled);
        schedules = set_schedule_enabled(&schedules, "nightly", true).unwrap();
        assert!(schedules[0].enabled);
        assert_eq!(
            remove_schedule(&schedules, "missing"),
            Err(ScheduleError::UnknownSchedule("missing".to_string()))
        );
        let remaining = remove_schedule(&schedules, "nightly").unwrap();
        assert!(remaining.is_empty());
    }

    #[test]
    fn scheduler_availability_matches_feature() {
        assert_eq!(
            scheduler_availability().is_available(),
            cfg!(feature = "product")
        );
        assert_eq!(
            scheduler_availability().reason().is_none(),
            cfg!(feature = "product")
        );
    }

    #[test]
    fn launch_plan_targets_one_named_schedule_and_respects_eligibility() {
        let mut sign_in = enabled_schedule(ScheduleTrigger::SignIn);
        sign_in.id = "sign-in".to_string();
        sign_in.protected_process_names = vec![" chrome.exe ".to_string()];

        let mut interval = enabled_schedule(ScheduleTrigger::Interval { minutes: 15 });
        interval.id = "interval".to_string();
        interval.last_run_ms = Some(1_000);
        interval.cooldown_minutes = 5;

        let mut disabled = enabled_schedule(ScheduleTrigger::SignIn);
        disabled.id = "disabled".to_string();
        disabled.enabled = false;

        let runtime = ScheduleRuntime::from_slices(
            &[sign_in, interval, disabled],
            &["explorer.exe".to_string(), "CHROME.EXE".to_string()],
        );

        assert_eq!(
            runtime.launch_plan("missing", 1_000, true, None),
            Err(ScheduleError::UnknownSchedule("missing".to_string()))
        );
        assert!(runtime
            .launch_plan("disabled", 1_000, true, None)
            .unwrap()
            .is_none());
        assert!(runtime
            .launch_plan("sign-in", 1_000, false, None)
            .unwrap()
            .is_none());
        let sign_in_due = runtime
            .launch_plan("sign-in", 1_000, true, None)
            .unwrap()
            .unwrap();
        assert_eq!(sign_in_due.plan.schedule_id, "sign-in");
        assert_eq!(
            sign_in_due.plan.operations,
            vec![MemoryOperation::LowPriorityStandbyList]
        );
        assert_eq!(
            sign_in_due.protected_process_names,
            vec!["chrome.exe".to_string(), "explorer.exe".to_string()]
        );
        assert_eq!(
            runtime
                .launch_plan("sign-in", 1_000, true, None)
                .unwrap()
                .unwrap(),
            sign_in_due
        );

        assert!(runtime
            .launch_plan("interval", 1_000 + 15 * 60_000 - 1, false, None)
            .unwrap()
            .is_none());
        let interval_due = runtime
            .launch_plan("interval", 1_000 + 15 * 60_000, false, None)
            .unwrap()
            .unwrap();
        assert_eq!(interval_due.plan.schedule_id, "interval");
        assert_eq!(
            interval_due.protected_process_names,
            vec!["explorer.exe".to_string(), "CHROME.EXE".to_string()]
        );
    }

    #[cfg(not(feature = "product"))]
    #[test]
    fn diagnostic_build_reports_scheduler_unavailable_and_never_registers() {
        let schedule = enabled_schedule(ScheduleTrigger::SignIn);
        assert!(!scheduler_availability().is_available());
        assert!(scheduler_availability().reason().is_some());

        let runtime = ScheduleRuntime::from_slices(&[schedule.clone()], &[]);
        assert!(matches!(
            runtime.registration_plan("C:\\Apps\\NorlithCleaner.exe", "PC\\jdoe"),
            Err(ScheduleError::SchedulerUnavailable(_))
        ));
        assert!(matches!(
            task_definition_for("C:\\Apps\\NorlithCleaner.exe", "PC\\jdoe", &schedule),
            Err(ScheduleError::SchedulerUnavailable(_))
        ));
        assert!(matches!(
            runtime.register_enabled("C:\\Apps\\NorlithCleaner.exe", "PC\\jdoe"),
            Err(ScheduleError::SchedulerUnavailable(_))
        ));
        assert!(matches!(
            register_schedule_task("C:\\Apps\\NorlithCleaner.exe", "PC\\jdoe", &schedule),
            Err(ScheduleError::SchedulerUnavailable(_))
        ));
        assert!(matches!(
            unregister_schedule_task("PC\\jdoe", "schedule-1"),
            Err(ScheduleError::SchedulerUnavailable(_))
        ));
    }

    #[cfg(feature = "product")]
    fn ok_output() -> TaskSchedulerOutput {
        TaskSchedulerOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    #[cfg(feature = "product")]
    #[test]
    fn registration_plan_builds_definitions_without_running_schtasks() {
        let executable = "C:\\Apps\\NorlithCleaner.exe";
        let user = "PC\\jdoe";

        let sign_in = enabled_schedule(ScheduleTrigger::SignIn);

        let mut interval = enabled_schedule(ScheduleTrigger::Interval { minutes: 15 });
        interval.id = "interval".to_string();

        let mut disabled = enabled_schedule(ScheduleTrigger::SignIn);
        disabled.id = "disabled".to_string();
        disabled.enabled = false;

        let mut low_memory = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 80.0,
        });
        low_memory.id = "low".to_string();

        let runtime =
            ScheduleRuntime::from_slices(&[sign_in, interval, disabled, low_memory.clone()], &[]);
        let plan = runtime.registration_plan(executable, user).unwrap();
        assert_eq!(plan.register.len(), 2);
        assert_eq!(plan.register[0].schedule_id, "schedule-1");
        assert_eq!(
            plan.register[0].task_name,
            "Norlith Cleaner Schedule (jdoe) [schedule-1]"
        );
        assert_eq!(plan.register[0].arguments, "--run-schedule \"schedule-1\"");
        assert!(plan.register[0].definition_xml.contains("<LogonTrigger>"));
        assert_eq!(plan.register[1].schedule_id, "interval");
        let interval_xml = &plan.register[1].definition_xml;
        assert!(interval_xml.contains("<Interval>PT15M</Interval>"));
        assert_eq!(plan.remove.len(), 1);
        assert_eq!(plan.remove[0].schedule_id, "disabled");
        assert_eq!(
            plan.remove[0].task_name,
            "Norlith Cleaner Schedule (jdoe) [disabled]"
        );

        assert!(matches!(
            task_definition_for(executable, user, &low_memory),
            Err(ScheduleError::TaskDefinitionRejected(_))
        ));

        let mut calls: Vec<Vec<String>> = Vec::new();
        let names = runtime
            .register_enabled_with(executable, user, |arguments| {
                calls.push(
                    arguments
                        .iter()
                        .map(|value| value.to_string())
                        .collect::<Vec<_>>(),
                );
                Ok(ok_output())
            })
            .unwrap();
        assert_eq!(names.len(), 2);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0][0], "/Create");
        assert_eq!(calls[0][1], "/TN");
        assert_eq!(calls[0][2], "Norlith Cleaner Schedule (jdoe) [schedule-1]");

        let mut removal_calls: Vec<Vec<String>> = Vec::new();
        let removed = unregister_schedule_task_with(user, "interval", |arguments| {
            removal_calls.push(
                arguments
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            );
            Ok(ok_output())
        })
        .unwrap();
        assert_eq!(removed, "Norlith Cleaner Schedule (jdoe) [interval]");
        assert_eq!(removal_calls[0][0], "/Delete");
        assert_eq!(removal_calls[0][2], removed);

        let failed = register_schedule_task_with(executable, user, &low_memory, |_| {
            Ok(TaskSchedulerOutput {
                exit_code: 5,
                stdout: String::new(),
                stderr: "Access is denied.".to_string(),
            })
        });
        assert!(matches!(
            failed,
            Err(ScheduleError::TaskDefinitionRejected(_))
        ));

        let runner_failed = register_schedule_task_with(
            executable,
            user,
            &enabled_schedule(ScheduleTrigger::SignIn),
            |_| {
                Ok(TaskSchedulerOutput {
                    exit_code: 5,
                    stdout: String::new(),
                    stderr: "Access is denied.".to_string(),
                })
            },
        );
        match runner_failed {
            Err(ScheduleError::TaskSchedulerFailed(message)) => {
                assert!(message.contains("Access is denied."));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn empty_schedules_never_evaluate_or_launch_removed_work() {
        let settings = CleanerSettings::default_settings();
        assert!(settings.schedules.is_empty());
        let mut runtime = ScheduleRuntime::new(&settings);
        assert!(runtime.evaluate(0, 1_000, Some(100.0), true).is_empty());
        assert_eq!(
            runtime.launch_plan("schedule-1", 1_000, true, Some(100.0)),
            Err(ScheduleError::UnknownSchedule("schedule-1".to_string()))
        );
        let outcome = ScheduledRunOutcome::from_summary("schedule-1", 2_000, sample_summary());
        assert_eq!(
            runtime.record_run(&outcome),
            Err(ScheduleError::UnknownSchedule("schedule-1".to_string()))
        );
    }
}
