//! The memory operations, their fixed descriptions, presets and the cleanup coordinator.

use std::collections::HashMap;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::memory::{MemorySnapshot, MemorySnapshotProvider, MemorySnapshotUnavailable};

/// One unit of memory work this program can perform. Members are declared in run order;
/// settings store the name, never the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemoryOperation {
    LowPriorityStandbyList,
    StandbyList,
    WorkingSets,
    ModifiedPageList,
    CombinedPageList,
    RegistryCache,
    ModifiedFileCache,
    SystemFileCache,
}

impl MemoryOperation {
    /// Every declared operation, in run order.
    pub const ALL: [MemoryOperation; 8] = [
        MemoryOperation::LowPriorityStandbyList,
        MemoryOperation::StandbyList,
        MemoryOperation::WorkingSets,
        MemoryOperation::ModifiedPageList,
        MemoryOperation::CombinedPageList,
        MemoryOperation::RegistryCache,
        MemoryOperation::ModifiedFileCache,
        MemoryOperation::SystemFileCache,
    ];

    /// The name written to the settings file.
    pub fn name(self) -> &'static str {
        match self {
            MemoryOperation::LowPriorityStandbyList => "LowPriorityStandbyList",
            MemoryOperation::StandbyList => "StandbyList",
            MemoryOperation::WorkingSets => "WorkingSets",
            MemoryOperation::ModifiedPageList => "ModifiedPageList",
            MemoryOperation::CombinedPageList => "CombinedPageList",
            MemoryOperation::RegistryCache => "RegistryCache",
            MemoryOperation::ModifiedFileCache => "ModifiedFileCache",
            MemoryOperation::SystemFileCache => "SystemFileCache",
        }
    }

    /// Parses a settings name, ignoring case.
    pub fn parse(name: &str) -> Option<MemoryOperation> {
        let trimmed = name.trim();
        for operation in MemoryOperation::ALL {
            if operation.name().eq_ignore_ascii_case(trimmed) {
                return Some(operation);
            }
        }
        None
    }

    /// Position in run order.
    pub fn order(self) -> usize {
        self as usize
    }
}

impl fmt::Display for MemoryOperation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// How much an operation costs the programs already running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationRisk {
    Low,
    Moderate,
    High,
}

/// What one operation does, in words a person choosing it can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryOperationInfo {
    pub operation: MemoryOperation,
    pub display_name: &'static str,
    pub description: &'static str,
    pub risk: OperationRisk,
    pub trade_off: &'static str,
    pub selected_by_default: bool,
}

impl MemoryOperationInfo {
    pub fn order(&self) -> usize {
        self.operation.order()
    }
}

/// The fixed description of every operation, and the rules for ordering a selection.
pub struct MemoryOperationCatalog;

const INFOS: [MemoryOperationInfo; 8] = [
    MemoryOperationInfo {
        operation: MemoryOperation::LowPriorityStandbyList,
        display_name: "Standby list, low priority",
        description: "Asks Windows to drop the cached pages it would give up first.",
        risk: OperationRisk::Low,
        trade_off: "Files that were just read may need to be read again. Windows already treats these pages as the cheapest to lose, so little else changes.",
        selected_by_default: true,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::StandbyList,
        display_name: "Standby list, all",
        description: "Asks Windows to drop every cached page, including the ones it kept because it expected to use them again.",
        risk: OperationRisk::Moderate,
        trade_off: "Programs you switch back to may open more slowly while their files are read from disk again.",
        selected_by_default: false,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::WorkingSets,
        display_name: "Working sets",
        description: "Asks every running program to hand back the memory it has not touched recently.",
        risk: OperationRisk::High,
        trade_off: "Every program on the machine is affected, not just this one. They stay running, but the next thing each of them does can stall while its memory is read back from disk.",
        selected_by_default: false,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::ModifiedPageList,
        display_name: "Modified page list",
        description: "Writes changes that are waiting in memory out to disk so the memory holding them can be reused.",
        risk: OperationRisk::Moderate,
        trade_off: "This writes to disk, so it can take a moment and it uses the drives.",
        selected_by_default: false,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::CombinedPageList,
        display_name: "Combined page list",
        description: "Asks Windows to merge identical pages that are held in memory more than once.",
        risk: OperationRisk::Low,
        trade_off: "Pages that were separate are shared, so changing one is slightly more work for Windows afterwards. The saving is only as large as the duplication that exists.",
        selected_by_default: true,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::RegistryCache,
        display_name: "Registry cache",
        description: "Flushes and releases the registry data Windows keeps in memory.",
        risk: OperationRisk::Moderate,
        trade_off: "The registry is read from disk again on the next access, which slows the first program that needs it. Nothing in the registry is changed.",
        selected_by_default: false,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::ModifiedFileCache,
        display_name: "Modified file cache",
        description: "Flushes what is waiting to be written to each fixed drive.",
        risk: OperationRisk::Moderate,
        trade_off: "Every fixed drive is flushed, so this can wait on slow or busy disks. Data that was already written is not affected.",
        selected_by_default: false,
    },
    MemoryOperationInfo {
        operation: MemoryOperation::SystemFileCache,
        display_name: "System file cache",
        description: "Shrinks the cache Windows uses for file reads.",
        risk: OperationRisk::High,
        trade_off: "File reads across the whole system lose their cache, so everything that reads files afterwards is slower until the cache fills again.",
        selected_by_default: false,
    },
];

impl MemoryOperationCatalog {
    /// Every operation, in the order they run.
    pub fn all() -> &'static [MemoryOperationInfo] {
        &INFOS
    }

    /// The operations selected on first launch.
    pub fn default_selection() -> Vec<MemoryOperation> {
        INFOS
            .iter()
            .filter(|info| info.selected_by_default)
            .map(|info| info.operation)
            .collect()
    }

    /// The description of one operation.
    pub fn get_info(operation: MemoryOperation) -> &'static MemoryOperationInfo {
        &INFOS[operation.order()]
    }

    /// Puts a selection into run order, with each operation present once.
    pub fn in_execution_order(operations: &[MemoryOperation]) -> Vec<MemoryOperation> {
        let mut ordered: Vec<MemoryOperation> = operations.to_vec();
        ordered.sort();
        ordered.dedup();
        ordered
    }
}

/// A named selection of operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupPreset {
    Conservative,
    Advanced,
    Custom,
}

/// The selections behind the preset names, and the rule for naming a selection.
pub struct CleanupPresetCatalog;

impl CleanupPresetCatalog {
    /// The operations a preset selects.
    pub fn selection_for(preset: CleanupPreset) -> Vec<MemoryOperation> {
        match preset {
            CleanupPreset::Conservative => MemoryOperationCatalog::default_selection(),
            CleanupPreset::Advanced => MemoryOperation::ALL.to_vec(),
            CleanupPreset::Custom => MemoryOperationCatalog::default_selection(),
        }
    }

    /// Names a selection, so the list can show which preset it currently matches.
    pub fn name_for(operations: &[MemoryOperation]) -> CleanupPreset {
        let selected = MemoryOperationCatalog::in_execution_order(operations);
        let conservative = MemoryOperationCatalog::in_execution_order(
            &CleanupPresetCatalog::selection_for(CleanupPreset::Conservative),
        );

        if selected == conservative {
            return CleanupPreset::Conservative;
        }

        let advanced = MemoryOperationCatalog::in_execution_order(&MemoryOperation::ALL.to_vec());

        if selected == advanced {
            return CleanupPreset::Advanced;
        }

        CleanupPreset::Custom
    }
}

/// What happened when one operation ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationOutcome {
    pub operation: MemoryOperation,
    pub succeeded: bool,
    pub duration: Duration,
    pub native_error_code: i32,
    pub failure_message: Option<String>,
}

impl OperationOutcome {
    pub fn success(operation: MemoryOperation) -> Self {
        Self {
            operation,
            succeeded: true,
            duration: Duration::ZERO,
            native_error_code: 0,
            failure_message: None,
        }
    }

    pub fn failure(
        operation: MemoryOperation,
        native_error_code: i32,
        message: impl Into<String>,
    ) -> Self {
        Self {
            operation,
            succeeded: false,
            duration: Duration::ZERO,
            native_error_code,
            failure_message: Some(message.into()),
        }
    }
}

/// Performs one memory operation and reports what happened.
pub trait MemoryOperationExecutor: Send + Sync {
    fn execute(&self, operation: MemoryOperation) -> OperationOutcome;
}

/// The record of one cleanup run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    pub before: MemorySnapshot,
    pub after: MemorySnapshot,
    pub outcomes: Vec<OperationOutcome>,
    pub started_at: SystemTime,
    pub finished_at: SystemTime,
}

impl CleanupReport {
    /// The change in available physical memory, in bytes.
    pub fn available_bytes_change(&self) -> i64 {
        self.after.available_physical_bytes as i64 - self.before.available_physical_bytes as i64
    }

    /// How long the whole run took.
    pub fn duration(&self) -> Duration {
        self.finished_at
            .duration_since(self.started_at)
            .unwrap_or(Duration::ZERO)
    }

    /// Whether every operation that ran succeeded.
    pub fn all_succeeded(&self) -> bool {
        self.outcomes.iter().all(|outcome| outcome.succeeded)
    }
}

/// Which part of a cleanup run is happening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupStage {
    Preparing,
    Running,
    Finishing,
}

/// One progress report from a cleanup run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupProgress {
    pub stage: CleanupStage,
    pub position: usize,
    pub total: usize,
    pub operation: Option<MemoryOperation>,
}

/// Why a cleanup run was refused or did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupRunError {
    EmptySelection,
    AlreadyRunning(String),
    Cancelled,
    SnapshotUnavailable(MemorySnapshotUnavailable),
}

impl CleanupRunError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, CleanupRunError::Cancelled)
    }
}

impl fmt::Display for CleanupRunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CleanupRunError::EmptySelection => {
                formatter.write_str("Select at least one operation to run.")
            }
            CleanupRunError::AlreadyRunning(message) => formatter.write_str(message),
            CleanupRunError::Cancelled => formatter.write_str("The operation was cancelled."),
            CleanupRunError::SnapshotUnavailable(error) => formatter.write_str(&error.message),
        }
    }
}

impl std::error::Error for CleanupRunError {}

impl From<MemorySnapshotUnavailable> for CleanupRunError {
    fn from(error: MemorySnapshotUnavailable) -> Self {
        CleanupRunError::SnapshotUnavailable(error)
    }
}

/// Runs a selection of memory operations, one at a time, and reports what happened.
pub struct CleanupCoordinator {
    snapshots: Arc<dyn MemorySnapshotProvider>,
    executor: Arc<dyn MemoryOperationExecutor>,
    operation_timeout: Duration,
    running: AtomicBool,
    outstanding: Mutex<HashMap<MemoryOperation, Arc<AtomicBool>>>,
}

impl CleanupCoordinator {
    /// How long one operation is given to return before the run gives up on it.
    pub const DEFAULT_OPERATION_TIMEOUT: Duration = Duration::from_secs(60);

    /// Creates a coordinator.
    pub fn new(
        snapshots: Arc<dyn MemorySnapshotProvider>,
        executor: Arc<dyn MemoryOperationExecutor>,
    ) -> Self {
        Self::with_timeout(
            snapshots,
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        )
    }

    /// Creates a coordinator with a stated operation timeout; zero is rejected as the default.
    pub fn with_timeout(
        snapshots: Arc<dyn MemorySnapshotProvider>,
        executor: Arc<dyn MemoryOperationExecutor>,
        operation_timeout: Duration,
    ) -> Self {
        let timeout = if operation_timeout.is_zero() {
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT
        } else {
            operation_timeout
        };

        Self {
            snapshots,
            executor,
            operation_timeout: timeout,
            running: AtomicBool::new(false),
            outstanding: Mutex::new(HashMap::new()),
        }
    }

    /// Whether a run is in progress right now.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Runs the selected operations and returns the report.
    pub fn run(
        &self,
        operations: &[MemoryOperation],
        mut progress: Option<&mut dyn FnMut(&CleanupProgress)>,
        cancel: Option<&AtomicBool>,
    ) -> Result<CleanupReport, CleanupRunError> {
        if operations.is_empty() {
            return Err(CleanupRunError::EmptySelection);
        }

        let ordered = MemoryOperationCatalog::in_execution_order(operations);

        if cancelled(cancel) {
            return Err(CleanupRunError::Cancelled);
        }

        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(CleanupRunError::AlreadyRunning(
                "A cleanup is already running.".to_string(),
            ));
        }

        let guard = RunningGuard(&self.running);

        self.refuse_outstanding(&ordered)?;

        let total = ordered.len();
        let started_at = SystemTime::now();

        if let Some(report) = progress.as_deref_mut() {
            report(&CleanupProgress {
                stage: CleanupStage::Preparing,
                position: 0,
                total,
                operation: None,
            });
        }

        if cancelled(cancel) {
            return Err(CleanupRunError::Cancelled);
        }

        let before = self.snapshots.get_snapshot()?;

        let mut outcomes = Vec::with_capacity(total);

        for (index, operation) in ordered.iter().copied().enumerate() {
            if cancelled(cancel) {
                return Err(CleanupRunError::Cancelled);
            }

            if let Some(report) = progress.as_deref_mut() {
                report(&CleanupProgress {
                    stage: CleanupStage::Running,
                    position: index,
                    total,
                    operation: Some(operation),
                });
            }

            let (outcome, timed_out) = self.run_one(operation);

            if timed_out && cancelled(cancel) {
                // The call was recorded as outstanding before this check, so cancelling does
                // not lose track of it. The run stops rather than reporting a fake timeout.
                return Err(CleanupRunError::Cancelled);
            }

            outcomes.push(outcome);
        }

        if let Some(report) = progress.as_deref_mut() {
            report(&CleanupProgress {
                stage: CleanupStage::Finishing,
                position: total,
                total,
                operation: None,
            });
        }

        if cancelled(cancel) {
            return Err(CleanupRunError::Cancelled);
        }

        let after = self.snapshots.get_snapshot()?;
        let finished_at = SystemTime::now();

        drop(guard);

        Ok(CleanupReport {
            before,
            after,
            outcomes,
            started_at,
            finished_at,
        })
    }

    fn refuse_outstanding(&self, ordered: &[MemoryOperation]) -> Result<(), CleanupRunError> {
        let mut names: Vec<&'static str> = Vec::new();

        let mut map = self.outstanding.lock().unwrap();
        map.retain(|_, done| !done.load(Ordering::SeqCst));

        for operation in ordered {
            if map.contains_key(operation) {
                names.push(MemoryOperationCatalog::get_info(*operation).display_name);
            }
        }
        drop(map);

        if names.is_empty() {
            return Ok(());
        }

        Err(CleanupRunError::AlreadyRunning(format!(
            "An earlier call has not returned yet: {}. Running it again while that call is still inside Windows would pile a second one on top of it. Try again in a moment.",
            names.join(", ")
        )))
    }

    fn run_one(&self, operation: MemoryOperation) -> (OperationOutcome, bool) {
        let executor = Arc::clone(&self.executor);
        let (sender, receiver) = mpsc::channel::<OperationOutcome>();
        let done = Arc::new(AtomicBool::new(false));
        let done_flag = Arc::clone(&done);
        let started = Instant::now();

        let spawned = thread::Builder::new()
            .name(format!("norlith-op-{}", operation.name()))
            .spawn(move || {
                let outcome = match catch_unwind(AssertUnwindSafe(|| executor.execute(operation))) {
                    Ok(outcome) => outcome,
                    Err(payload) => {
                        OperationOutcome::failure(operation, 0, panic_message(payload.as_ref()))
                    }
                };

                let _ = sender.send(outcome);
                done_flag.store(true, Ordering::SeqCst);
            });

        if spawned.is_err() {
            done.store(true, Ordering::SeqCst);
            return (
                OperationOutcome::failure(
                    operation,
                    0,
                    "A worker thread could not be created for the operation.",
                ),
                false,
            );
        }

        match receiver.recv_timeout(self.operation_timeout) {
            Ok(mut outcome) => {
                outcome.operation = operation;
                outcome.duration = started.elapsed();
                (outcome, false)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.outstanding
                    .lock()
                    .unwrap()
                    .insert(operation, Arc::clone(&done));

                (
                    OperationOutcome {
                        operation,
                        succeeded: false,
                        duration: self.operation_timeout,
                        native_error_code: 0,
                        failure_message: Some(timeout_message(self.operation_timeout)),
                    },
                    true,
                )
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => (
                OperationOutcome::failure(
                    operation,
                    0,
                    "The operation ended without returning a result.",
                ),
                false,
            ),
        }
    }
}

fn timeout_message(timeout: Duration) -> String {
    format!(
        "The operation did not return within {:.0} seconds and the run stopped waiting for it.",
        timeout.as_secs_f64()
    )
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "The operation panicked.".to_string()
    }
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel
        .map(|flag| flag.load(Ordering::SeqCst))
        .unwrap_or(false)
}

struct RunningGuard<'a>(&'a AtomicBool);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Condvar;

    struct FixedProvider {
        available: Vec<u64>,
        reads: AtomicUsize,
        fail_first: bool,
    }

    impl FixedProvider {
        fn new(available: &[u64]) -> Self {
            Self {
                available: if available.is_empty() {
                    vec![1_000]
                } else {
                    available.to_vec()
                },
                reads: AtomicUsize::new(0),
                fail_first: false,
            }
        }

        fn fails_once() -> Self {
            Self {
                available: vec![9_000],
                reads: AtomicUsize::new(0),
                fail_first: true,
            }
        }
    }

    impl MemorySnapshotProvider for FixedProvider {
        fn get_snapshot(&self) -> Result<MemorySnapshot, MemorySnapshotUnavailable> {
            let index = self.reads.fetch_add(1, Ordering::SeqCst);
            if self.fail_first && index == 0 {
                return Err(MemorySnapshotUnavailable::new(
                    5,
                    "Memory could not be read.",
                ));
            }
            let value = self.available[index.min(self.available.len() - 1)];
            Ok(MemorySnapshot {
                total_physical_bytes: 16_000,
                available_physical_bytes: value,
                commit_limit_bytes: 20_000,
                commit_charge_bytes: 8_000,
                captured_at: SystemTime::UNIX_EPOCH,
            })
        }
    }

    type ExecutorFn = Box<dyn Fn(MemoryOperation) -> OperationOutcome + Send + Sync>;

    struct RecordingExecutor {
        ran: Arc<Mutex<Vec<MemoryOperation>>>,
        behaviour: ExecutorFn,
    }

    impl RecordingExecutor {
        fn recording() -> (Self, Arc<Mutex<Vec<MemoryOperation>>>) {
            let ran = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    ran: Arc::clone(&ran),
                    behaviour: Box::new(|operation| OperationOutcome::success(operation)),
                },
                ran,
            )
        }

        fn with_fn(
            behaviour: impl Fn(MemoryOperation) -> OperationOutcome + Send + Sync + 'static,
        ) -> (Self, Arc<Mutex<Vec<MemoryOperation>>>) {
            let ran = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    ran: Arc::clone(&ran),
                    behaviour: Box::new(behaviour),
                },
                ran,
            )
        }
    }

    impl MemoryOperationExecutor for RecordingExecutor {
        fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
            self.ran.lock().unwrap().push(operation);
            (self.behaviour)(operation)
        }
    }

    fn coordinator_with(
        provider: FixedProvider,
        executor: RecordingExecutor,
        timeout: Duration,
    ) -> CleanupCoordinator {
        CleanupCoordinator::with_timeout(Arc::new(provider), Arc::new(executor), timeout)
    }

    #[test]
    fn operations_run_in_catalog_order_regardless_of_request_order() {
        let (executor, ran) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        let report = coordinator
            .run(
                &[
                    MemoryOperation::SystemFileCache,
                    MemoryOperation::LowPriorityStandbyList,
                    MemoryOperation::WorkingSets,
                ],
                None,
                None,
            )
            .unwrap();

        assert_eq!(
            *ran.lock().unwrap(),
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::WorkingSets,
                MemoryOperation::SystemFileCache,
            ]
        );
        assert_eq!(report.outcomes.len(), 3);
    }

    #[test]
    fn one_failed_operation_does_not_stop_the_ones_after_it() {
        let (executor, ran) = RecordingExecutor::with_fn(|operation| {
            if operation == MemoryOperation::StandbyList {
                OperationOutcome::failure(operation, 5, "Access is denied.")
            } else {
                OperationOutcome::success(operation)
            }
        });
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        let report = coordinator
            .run(
                &[
                    MemoryOperation::LowPriorityStandbyList,
                    MemoryOperation::StandbyList,
                    MemoryOperation::WorkingSets,
                ],
                None,
                None,
            )
            .unwrap();

        assert_eq!(report.outcomes.len(), 3);
        assert!(report.outcomes[0].succeeded);
        assert!(!report.outcomes[1].succeeded);
        assert!(report.outcomes[2].succeeded);
        assert!(!report.all_succeeded());
        assert_eq!(ran.lock().unwrap().len(), 3);
    }

    #[test]
    fn an_executor_that_panics_is_recorded_as_a_failure_and_the_run_continues() {
        let (executor, _) = RecordingExecutor::with_fn(|operation| {
            if operation == MemoryOperation::ModifiedPageList {
                panic!("The operation failed.");
            }
            OperationOutcome::success(operation)
        });
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        let report = coordinator
            .run(
                &[
                    MemoryOperation::ModifiedPageList,
                    MemoryOperation::SystemFileCache,
                ],
                None,
                None,
            )
            .unwrap();

        assert_eq!(report.outcomes.len(), 2);
        assert!(!report.outcomes[0].succeeded);
        assert!(report.outcomes[0].failure_message.is_some());
        assert!(report.outcomes[1].succeeded);
    }

    struct BlockingExecutor {
        entered: Arc<(Mutex<bool>, Condvar)>,
        release: Arc<(Mutex<bool>, Condvar)>,
        calls: Arc<AtomicUsize>,
    }

    impl BlockingExecutor {
        fn new() -> (
            Self,
            Arc<(Mutex<bool>, Condvar)>,
            Arc<(Mutex<bool>, Condvar)>,
        ) {
            let entered = Arc::new((Mutex::new(false), Condvar::new()));
            let release = Arc::new((Mutex::new(false), Condvar::new()));
            (
                Self {
                    entered: Arc::clone(&entered),
                    release: Arc::clone(&release),
                    calls: Arc::new(AtomicUsize::new(0)),
                },
                entered,
                release,
            )
        }
    }

    impl MemoryOperationExecutor for BlockingExecutor {
        fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let (entered_lock, entered_cv) = &*self.entered;
            *entered_lock.lock().unwrap() = true;
            entered_cv.notify_all();

            let (release_lock, release_cv) = &*self.release;
            let mut released = release_lock.lock().unwrap();
            while !*released {
                released = release_cv.wait(released).unwrap();
            }
            drop(released);

            OperationOutcome::success(operation)
        }
    }

    fn wait_until_entered(entered: &Arc<(Mutex<bool>, Condvar)>) {
        let (lock, cv) = &**entered;
        let mut value = lock.lock().unwrap();
        while !*value {
            value = cv.wait(value).unwrap();
        }
    }

    fn release(release: &Arc<(Mutex<bool>, Condvar)>) {
        let (lock, cv) = &**release;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }

    #[test]
    fn a_second_run_is_refused_while_the_first_is_still_running() {
        let (executor, entered, release_flag) = BlockingExecutor::new();
        let calls = Arc::clone(&executor.calls);
        let coordinator =
            CleanupCoordinator::new(Arc::new(FixedProvider::new(&[])), Arc::new(executor));

        let first = thread::scope(|scope| {
            let handle =
                scope.spawn(|| coordinator.run(&[MemoryOperation::StandbyList], None, None));
            wait_until_entered(&entered);
            assert!(coordinator.is_running());

            let refused = coordinator.run(&[MemoryOperation::StandbyList], None, None);
            assert!(matches!(refused, Err(CleanupRunError::AlreadyRunning(_))));

            release(&release_flag);
            handle.join().unwrap().unwrap()
        });

        assert_eq!(first.outcomes.len(), 1);
        assert!(!coordinator.is_running());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_operation_that_does_not_return_does_not_stop_the_ones_after_it() {
        let release_gate = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        struct BlockingFirst {
            release: Arc<(Mutex<bool>, Condvar)>,
            calls: Arc<AtomicUsize>,
        }
        impl MemoryOperationExecutor for BlockingFirst {
            fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    let (lock, cv) = &*self.release;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = cv.wait(released).unwrap();
                    }
                }
                OperationOutcome::success(operation)
            }
        }

        let coordinator = CleanupCoordinator::with_timeout(
            Arc::new(FixedProvider::new(&[])),
            Arc::new(BlockingFirst {
                release: Arc::clone(&release_gate),
                calls,
            }),
            Duration::from_millis(200),
        );

        let report = coordinator
            .run(
                &[MemoryOperation::StandbyList, MemoryOperation::WorkingSets],
                None,
                None,
            )
            .unwrap();

        assert_eq!(report.outcomes.len(), 2);
        assert!(!report.outcomes[0].succeeded);
        let message = report.outcomes[0].failure_message.clone().unwrap();
        assert!(message.contains("did not return"));
        assert_eq!(report.outcomes[1].operation, MemoryOperation::WorkingSets);
        assert!(report.outcomes[1].succeeded);
        assert!(!coordinator.is_running());

        release(&release_gate);
    }

    #[test]
    fn an_operation_whose_call_never_returned_is_refused_until_it_does() {
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release_flag = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));

        struct BlockingFirst {
            entered: Arc<(Mutex<bool>, Condvar)>,
            release: Arc<(Mutex<bool>, Condvar)>,
            calls: Arc<AtomicUsize>,
        }
        impl MemoryOperationExecutor for BlockingFirst {
            fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    let (lock, cv) = &*self.entered;
                    *lock.lock().unwrap() = true;
                    cv.notify_all();

                    let (lock, cv) = &*self.release;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = cv.wait(released).unwrap();
                    }
                }
                OperationOutcome::success(operation)
            }
        }

        let coordinator = CleanupCoordinator::with_timeout(
            Arc::new(FixedProvider::new(&[])),
            Arc::new(BlockingFirst {
                entered: Arc::clone(&entered),
                release: Arc::clone(&release_flag),
                calls,
            }),
            Duration::from_millis(200),
        );

        // First run enters the operation and times out; wait for it to be entered.
        let first = thread::scope(|scope| {
            let handle = scope
                .spawn(|| coordinator.run(&[MemoryOperation::LowPriorityStandbyList], None, None));
            wait_until_entered(&entered);
            let report = handle.join().unwrap().unwrap();
            assert!(!report.outcomes[0].succeeded);

            let refused = coordinator.run(&[MemoryOperation::LowPriorityStandbyList], None, None);
            match refused {
                Err(CleanupRunError::AlreadyRunning(message)) => {
                    assert!(message.contains("Standby list, low priority"))
                }
                other => panic!("expected already running, got {other:?}"),
            }

            let other = coordinator
                .run(&[MemoryOperation::WorkingSets], None, None)
                .unwrap();
            assert!(other.outcomes[0].succeeded);

            report
        });
        let _ = first;

        release(&release_flag);

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match coordinator.run(&[MemoryOperation::LowPriorityStandbyList], None, None) {
                Ok(report) => {
                    assert!(report.outcomes[0].succeeded);
                    break;
                }
                Err(CleanupRunError::AlreadyRunning(_)) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }
    }

    #[test]
    fn a_cancelled_run_records_the_call_it_abandoned() {
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release_flag = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));

        struct BlockingFirst {
            entered: Arc<(Mutex<bool>, Condvar)>,
            release: Arc<(Mutex<bool>, Condvar)>,
            calls: Arc<AtomicUsize>,
        }
        impl MemoryOperationExecutor for BlockingFirst {
            fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    let (lock, cv) = &*self.entered;
                    *lock.lock().unwrap() = true;
                    cv.notify_all();

                    let (lock, cv) = &*self.release;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = cv.wait(released).unwrap();
                    }
                }
                OperationOutcome::success(operation)
            }
        }

        let coordinator = Arc::new(CleanupCoordinator::with_timeout(
            Arc::new(FixedProvider::new(&[])),
            Arc::new(BlockingFirst {
                entered: Arc::clone(&entered),
                release: Arc::clone(&release_flag),
                calls,
            }),
            Duration::from_millis(200),
        ));

        let cancel = Arc::new(AtomicBool::new(false));
        let scoped = {
            let coordinator = Arc::clone(&coordinator);
            let cancel = Arc::clone(&cancel);
            thread::scope(|scope| {
                let handle = scope.spawn(|| {
                    coordinator.run(&[MemoryOperation::StandbyList], None, Some(&cancel))
                });
                wait_until_entered(&entered);
                cancel.store(true, Ordering::SeqCst);
                handle.join().unwrap()
            })
        };

        assert!(scoped.is_err() && scoped.unwrap_err().is_cancelled());

        let refusal = coordinator.run(&[MemoryOperation::StandbyList], None, None);
        match refusal {
            Err(CleanupRunError::AlreadyRunning(message)) => {
                assert!(message.contains("Standby list, all"))
            }
            other => panic!("expected already running, got {other:?}"),
        }

        release(&release_flag);
    }

    #[test]
    fn a_run_that_finishes_leaves_the_coordinator_usable() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        coordinator
            .run(&[MemoryOperation::LowPriorityStandbyList], None, None)
            .unwrap();
        coordinator
            .run(&[MemoryOperation::LowPriorityStandbyList], None, None)
            .unwrap();

        assert!(!coordinator.is_running());
    }

    #[test]
    fn an_empty_selection_is_rejected() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        assert_eq!(
            coordinator.run(&[], None, None),
            Err(CleanupRunError::EmptySelection)
        );
    }

    #[test]
    fn a_cancelled_run_is_stopped_before_any_operation_runs() {
        let (executor, ran) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );
        let cancel = AtomicBool::new(true);

        let result = coordinator.run(&[MemoryOperation::StandbyList], None, Some(&cancel));

        assert_eq!(result, Err(CleanupRunError::Cancelled));
        assert!(ran.lock().unwrap().is_empty());
        assert!(!coordinator.is_running());
    }

    #[test]
    fn the_report_states_the_measured_change_in_available_memory() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[1_000, 1_800]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        let report = coordinator
            .run(&[MemoryOperation::StandbyList], None, None)
            .unwrap();

        assert_eq!(report.available_bytes_change(), 800);
        assert_eq!(report.before.available_physical_bytes, 1_000);
        assert_eq!(report.after.available_physical_bytes, 1_800);
        assert!(report.finished_at >= report.started_at);
    }

    #[test]
    fn the_report_records_when_available_memory_falls() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[2_000, 1_500]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        let report = coordinator
            .run(&[MemoryOperation::StandbyList], None, None)
            .unwrap();

        assert_eq!(report.available_bytes_change(), -500);
    }

    #[test]
    fn progress_names_each_operation_before_it_runs_and_finishes_after_the_last() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::new(&[]),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );
        let mut reports: Vec<CleanupProgress> = Vec::new();
        let mut collect = |progress: &CleanupProgress| reports.push(*progress);

        coordinator
            .run(
                &[
                    MemoryOperation::WorkingSets,
                    MemoryOperation::LowPriorityStandbyList,
                ],
                Some(&mut collect),
                None,
            )
            .unwrap();

        assert_eq!(reports[0].stage, CleanupStage::Preparing);
        assert_eq!(reports.last().unwrap().stage, CleanupStage::Finishing);

        let running: Vec<&CleanupProgress> = reports
            .iter()
            .filter(|report| report.stage == CleanupStage::Running)
            .collect();
        assert_eq!(running.len(), 2);
        assert_eq!(
            running[0].operation,
            Some(MemoryOperation::LowPriorityStandbyList)
        );
        assert_eq!(running[1].operation, Some(MemoryOperation::WorkingSets));
        assert_eq!(running[0].position, 0);
        assert_eq!(running[1].position, 1);
        assert!(running.iter().all(|report| report.total == 2));
    }

    #[test]
    fn a_memory_reading_that_fails_leaves_the_coordinator_usable() {
        let (executor, _) = RecordingExecutor::recording();
        let coordinator = coordinator_with(
            FixedProvider::fails_once(),
            executor,
            CleanupCoordinator::DEFAULT_OPERATION_TIMEOUT,
        );

        assert!(matches!(
            coordinator.run(&[MemoryOperation::StandbyList], None, None),
            Err(CleanupRunError::SnapshotUnavailable(_))
        ));
        assert!(!coordinator.is_running());

        let report = coordinator
            .run(&[MemoryOperation::StandbyList], None, None)
            .unwrap();
        assert_eq!(report.outcomes.len(), 1);
        assert!(!coordinator.is_running());
    }

    #[test]
    fn cancelling_during_a_run_stops_before_the_next_operation_and_frees_the_gate() {
        let cancel = Arc::new(AtomicBool::new(false));
        let ran = Arc::new(Mutex::new(Vec::new()));

        struct CancellingExecutor {
            cancel: Arc<AtomicBool>,
            ran: Arc<Mutex<Vec<MemoryOperation>>>,
        }
        impl MemoryOperationExecutor for CancellingExecutor {
            fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
                let mut guard = self.ran.lock().unwrap();
                guard.push(operation);
                if guard.len() == 1 {
                    self.cancel.store(true, Ordering::SeqCst);
                }
                OperationOutcome::success(operation)
            }
        }

        let coordinator = CleanupCoordinator::new(
            Arc::new(FixedProvider::new(&[])),
            Arc::new(CancellingExecutor {
                cancel: Arc::clone(&cancel),
                ran: Arc::clone(&ran),
            }),
        );

        let result = coordinator.run(
            &[
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::StandbyList,
                MemoryOperation::WorkingSets,
            ],
            None,
            Some(&cancel),
        );

        assert!(matches!(result, Err(CleanupRunError::Cancelled)));
        assert_eq!(
            *ran.lock().unwrap(),
            vec![MemoryOperation::LowPriorityStandbyList]
        );
        assert!(!coordinator.is_running());
    }

    #[test]
    fn a_run_that_panicked_leaves_the_coordinator_usable() {
        let calls = Arc::new(AtomicUsize::new(0));
        struct ThrowsOnce {
            calls: Arc<AtomicUsize>,
        }
        impl MemoryOperationExecutor for ThrowsOnce {
            fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("The operation threw.");
                }
                OperationOutcome::success(operation)
            }
        }

        let coordinator = CleanupCoordinator::new(
            Arc::new(FixedProvider::new(&[])),
            Arc::new(ThrowsOnce { calls }),
        );

        let first = coordinator
            .run(&[MemoryOperation::LowPriorityStandbyList], None, None)
            .unwrap();
        assert!(!first.all_succeeded());
        assert!(!coordinator.is_running());

        let second = coordinator
            .run(&[MemoryOperation::LowPriorityStandbyList], None, None)
            .unwrap();
        assert!(second.all_succeeded());
    }

    #[test]
    fn catalog_covers_each_operation_once_in_run_order() {
        let infos = MemoryOperationCatalog::all();
        assert_eq!(infos.len(), MemoryOperation::ALL.len());
        for (index, info) in infos.iter().enumerate() {
            assert_eq!(info.operation, MemoryOperation::ALL[index]);
            assert!(!info.display_name.trim().is_empty());
            assert!(!info.description.trim().is_empty());
            assert!(!info.trade_off.trim().is_empty());
            if index > 0 {
                assert!(infos[index - 1].order() < info.order());
            }
        }
    }

    #[test]
    fn least_disruptive_operations_are_selected_by_default() {
        let low_risk: Vec<MemoryOperation> = MemoryOperationCatalog::all()
            .iter()
            .filter(|info| info.risk == OperationRisk::Low)
            .map(|info| info.operation)
            .collect();
        assert_eq!(MemoryOperationCatalog::default_selection(), low_risk);
        assert_eq!(
            CleanupPresetCatalog::name_for(&MemoryOperationCatalog::default_selection()),
            CleanupPreset::Conservative
        );
    }

    #[test]
    fn a_selection_is_sorted_into_run_order_and_deduplicated() {
        assert_eq!(
            MemoryOperationCatalog::in_execution_order(&[
                MemoryOperation::SystemFileCache,
                MemoryOperation::WorkingSets,
                MemoryOperation::LowPriorityStandbyList,
            ]),
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::WorkingSets,
                MemoryOperation::SystemFileCache,
            ]
        );
        assert_eq!(
            MemoryOperationCatalog::in_execution_order(&[
                MemoryOperation::StandbyList,
                MemoryOperation::StandbyList,
            ]),
            vec![MemoryOperation::StandbyList]
        );
    }

    #[test]
    fn presets_match_their_selections_and_other_selections_are_custom() {
        let conservative = CleanupPresetCatalog::selection_for(CleanupPreset::Conservative);
        assert!(conservative.iter().all(|operation| {
            MemoryOperationCatalog::get_info(*operation).risk == OperationRisk::Low
        }));
        let advanced = CleanupPresetCatalog::selection_for(CleanupPreset::Advanced);
        assert_eq!(advanced.len(), MemoryOperationCatalog::all().len());
        assert_eq!(
            CleanupPresetCatalog::name_for(&conservative),
            CleanupPreset::Conservative
        );
        assert_eq!(
            CleanupPresetCatalog::name_for(&advanced),
            CleanupPreset::Advanced
        );
        assert_eq!(
            CleanupPresetCatalog::name_for(&[
                MemoryOperation::StandbyList,
                MemoryOperation::RegistryCache,
            ]),
            CleanupPreset::Custom
        );
        let mut reversed = advanced.clone();
        reversed.reverse();
        assert_eq!(
            CleanupPresetCatalog::name_for(&reversed),
            CleanupPreset::Advanced
        );
    }
}
