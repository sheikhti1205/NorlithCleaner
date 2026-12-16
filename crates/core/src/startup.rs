//! Rules around starting with Windows, and the one supported Windows floor.

/// The build number of the first Windows 11 release.
pub const MINIMUM_WINDOWS_BUILD: i32 = 22000;

/// Whether a Windows build number is one this program supports.
pub fn is_supported_windows_build(build: i32) -> bool {
    build >= MINIMUM_WINDOWS_BUILD
}

/// Whether the program is registered to start when the user signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStartState {
    NotRegistered,
    Registered,
    RegisteredElsewhere,
}

/// The registration that makes the program start at sign-in.
pub trait AutoStartRegistration: Send + Sync {
    /// Reads the current state without changing anything.
    fn get_state(&self) -> Result<AutoStartState, String>;

    /// Turns the registration on or off.
    fn set_enabled(&self, enabled: bool) -> Result<(), String>;
}

/// Whether the machine does not already do what `wanted` asks for.
pub fn needs_change(machine: AutoStartState, wanted: bool) -> bool {
    if wanted {
        machine != AutoStartState::Registered
    } else {
        machine != AutoStartState::NotRegistered
    }
}

/// What stopped the settings file from following the machine, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInCaptureProblem {
    None,
    MachineUnreadable,
    SaveFailed,
}

/// What the machine reports about sign-in, and what the settings file holds afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInCaptureState {
    pub machine: Option<AutoStartState>,
    pub run_at_logon: bool,
    pub problem: SignInCaptureProblem,
    pub detail: Option<String>,
}

/// Compares the machine's sign-in entry with the settings file and writes the machine's
/// answer back when they differ.
pub fn capture_sign_in(
    registration: &dyn AutoStartRegistration,
    saved: bool,
    save: impl FnOnce(bool) -> Result<(), String>,
) -> SignInCaptureState {
    let machine = match registration.get_state() {
        Ok(machine) => machine,
        Err(detail) => {
            return SignInCaptureState {
                machine: None,
                run_at_logon: saved,
                problem: SignInCaptureProblem::MachineUnreadable,
                detail: Some(detail),
            }
        }
    };

    let registered = machine == AutoStartState::Registered;

    if registered == saved {
        return SignInCaptureState {
            machine: Some(machine),
            run_at_logon: saved,
            problem: SignInCaptureProblem::None,
            detail: None,
        };
    }

    match save(registered) {
        Ok(()) => SignInCaptureState {
            machine: Some(machine),
            run_at_logon: registered,
            problem: SignInCaptureProblem::None,
            detail: None,
        },
        Err(detail) => SignInCaptureState {
            machine: Some(machine),
            run_at_logon: saved,
            problem: SignInCaptureProblem::SaveFailed,
            detail: Some(detail),
        },
    }
}

/// What happened when the sign-in entry was reconciled with a wanted state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInProblem {
    None,
    MachineUnreadable,
    ChangeRefused,
    MachineUnreadableAfterRefusal,
}

/// The sign-in setting to store after a reconciliation, and what went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInOutcome {
    pub run_at_logon: bool,
    pub problem: SignInProblem,
    pub detail: Option<String>,
}

/// Brings the sign-in entry in line with a wanted state and says what the settings file
/// should then hold.
pub fn reconcile_sign_in(
    registration: &dyn AutoStartRegistration,
    wanted: bool,
    before: bool,
) -> SignInOutcome {
    let machine = match registration.get_state() {
        Ok(machine) => machine,
        Err(detail) => {
            return SignInOutcome {
                run_at_logon: before,
                problem: SignInProblem::MachineUnreadable,
                detail: Some(detail),
            }
        }
    };

    if !needs_change(machine, wanted) {
        return SignInOutcome {
            run_at_logon: machine == AutoStartState::Registered,
            problem: SignInProblem::None,
            detail: None,
        };
    }

    match registration.set_enabled(wanted) {
        Ok(()) => SignInOutcome {
            run_at_logon: wanted,
            problem: SignInProblem::None,
            detail: None,
        },
        Err(detail) => {
            let after = match registration.get_state() {
                Ok(after) => after,
                Err(_) => {
                    return SignInOutcome {
                        run_at_logon: before,
                        problem: SignInProblem::MachineUnreadableAfterRefusal,
                        detail: Some(detail),
                    }
                }
            };

            if needs_change(after, wanted) {
                SignInOutcome {
                    run_at_logon: after == AutoStartState::Registered,
                    problem: SignInProblem::ChangeRefused,
                    detail: Some(detail),
                }
            } else {
                SignInOutcome {
                    run_at_logon: after == AutoStartState::Registered,
                    problem: SignInProblem::None,
                    detail: None,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[test]
    fn windows_11_is_the_floor() {
        assert!(!is_supported_windows_build(19045));
        assert!(!is_supported_windows_build(21999));
        assert!(is_supported_windows_build(22000));
        assert!(is_supported_windows_build(22621));
        assert!(is_supported_windows_build(26100));
    }

    #[test]
    fn the_machine_is_changed_only_when_it_does_not_match_the_wanted_state() {
        use AutoStartState::*;
        let cases = [
            (NotRegistered, true, true),
            (Registered, true, false),
            (RegisteredElsewhere, true, true),
            (NotRegistered, false, false),
            (Registered, false, true),
            (RegisteredElsewhere, false, true),
        ];
        for (machine, wanted, expected) in cases {
            assert_eq!(needs_change(machine, wanted), expected);
        }
    }

    struct FakeRegistration {
        reads: Mutex<VecDeque<AutoStartState>>,
        changes: Mutex<Vec<bool>>,
        change_throws: bool,
        read_count: std::sync::atomic::AtomicUsize,
    }

    impl FakeRegistration {
        fn new(states: &[AutoStartState]) -> Self {
            Self {
                reads: Mutex::new(states.iter().copied().collect()),
                changes: Mutex::new(Vec::new()),
                change_throws: false,
                read_count: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn refusing(states: &[AutoStartState]) -> Self {
            Self {
                change_throws: true,
                ..Self::new(states)
            }
        }
    }

    impl AutoStartRegistration for FakeRegistration {
        fn get_state(&self) -> Result<AutoStartState, String> {
            self.read_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut reads = self.reads.lock().unwrap();
            reads
                .pop_front()
                .ok_or_else(|| "The sign-in task could not be read.".to_string())
        }

        fn set_enabled(&self, enabled: bool) -> Result<(), String> {
            self.changes.lock().unwrap().push(enabled);
            if self.change_throws {
                Err("The sign-in task could not be changed.".to_string())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn a_machine_that_matches_the_file_writes_nothing() {
        for (machine, saved) in [
            (AutoStartState::Registered, true),
            (AutoStartState::NotRegistered, false),
            (AutoStartState::RegisteredElsewhere, false),
        ] {
            let registration = FakeRegistration::new(&[machine]);
            let mut writes = Vec::new();
            let result = capture_sign_in(&registration, saved, |value| {
                writes.push(value);
                Ok(())
            });
            assert!(writes.is_empty());
            assert_eq!(result.run_at_logon, saved);
            assert_eq!(result.problem, SignInCaptureProblem::None);
            assert_eq!(result.machine, Some(machine));
        }
    }

    #[test]
    fn a_machine_that_disagrees_replaces_the_stored_value() {
        for (machine, saved, expected) in [
            (AutoStartState::Registered, false, true),
            (AutoStartState::NotRegistered, true, false),
            (AutoStartState::RegisteredElsewhere, true, false),
        ] {
            let registration = FakeRegistration::new(&[machine]);
            let mut writes = Vec::new();
            let result = capture_sign_in(&registration, saved, |value| {
                writes.push(value);
                Ok(())
            });
            assert_eq!(writes, vec![expected]);
            assert_eq!(result.run_at_logon, expected);
            assert_eq!(result.problem, SignInCaptureProblem::None);
        }
    }

    #[test]
    fn an_unreadable_machine_keeps_the_stored_value_and_writes_nothing() {
        let registration = FakeRegistration::new(&[]);
        let mut writes = Vec::new();
        let result = capture_sign_in(&registration, true, |value| {
            writes.push(value);
            Ok(())
        });
        assert!(writes.is_empty());
        assert!(result.run_at_logon);
        assert_eq!(result.machine, None);
        assert_eq!(result.problem, SignInCaptureProblem::MachineUnreadable);
        assert!(result.detail.is_some());
    }

    #[test]
    fn a_failed_save_keeps_the_stored_value_and_reports_it() {
        let registration = FakeRegistration::new(&[AutoStartState::NotRegistered]);
        let result = capture_sign_in(&registration, true, |_| {
            Err("The file is read-only.".to_string())
        });
        assert!(result.run_at_logon);
        assert_eq!(result.problem, SignInCaptureProblem::SaveFailed);
        assert_eq!(result.detail.as_deref(), Some("The file is read-only."));
        assert_eq!(result.machine, Some(AutoStartState::NotRegistered));
    }

    #[test]
    fn a_machine_that_already_matches_is_left_alone() {
        for (machine, wanted, expected) in [
            (AutoStartState::Registered, true, true),
            (AutoStartState::NotRegistered, false, false),
        ] {
            let registration = FakeRegistration::new(&[machine]);
            let result = reconcile_sign_in(&registration, wanted, !wanted);
            assert_eq!(result.run_at_logon, expected);
            assert_eq!(result.problem, SignInProblem::None);
            assert!(registration.changes.lock().unwrap().is_empty());
            assert_eq!(
                registration
                    .read_count
                    .load(std::sync::atomic::Ordering::SeqCst),
                1
            );
        }
    }

    #[test]
    fn a_mismatched_machine_is_changed() {
        for (machine, wanted, expected) in [
            (AutoStartState::NotRegistered, true, true),
            (AutoStartState::RegisteredElsewhere, true, true),
            (AutoStartState::Registered, false, false),
            (AutoStartState::RegisteredElsewhere, false, false),
        ] {
            let registration = FakeRegistration::new(&[machine]);
            let result = reconcile_sign_in(&registration, wanted, !wanted);
            assert_eq!(result.run_at_logon, expected);
            assert_eq!(result.problem, SignInProblem::None);
            assert_eq!(*registration.changes.lock().unwrap(), vec![wanted]);
        }
    }

    #[test]
    fn an_unreadable_machine_leaves_the_saved_choice_alone() {
        let registration = FakeRegistration::new(&[]);
        let result = reconcile_sign_in(&registration, true, false);
        assert!(!result.run_at_logon);
        assert_eq!(result.problem, SignInProblem::MachineUnreadable);
        assert!(result.detail.is_some());
        assert!(registration.changes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_refused_change_stores_what_the_machine_still_reports() {
        let registration =
            FakeRegistration::refusing(&[AutoStartState::Registered, AutoStartState::Registered]);
        let result = reconcile_sign_in(&registration, false, false);
        assert!(result.run_at_logon);
        assert_eq!(result.problem, SignInProblem::ChangeRefused);
        assert_eq!(*registration.changes.lock().unwrap(), vec![false]);
        assert_eq!(
            registration
                .read_count
                .load(std::sync::atomic::Ordering::SeqCst),
            2
        );
    }

    #[test]
    fn a_failed_change_that_reached_the_wanted_state_is_not_a_refusal() {
        let registration = FakeRegistration::refusing(&[
            AutoStartState::Registered,
            AutoStartState::NotRegistered,
        ]);
        let result = reconcile_sign_in(&registration, false, true);
        assert!(!result.run_at_logon);
        assert_eq!(result.problem, SignInProblem::None);
        assert!(result.detail.is_none());
    }

    #[test]
    fn a_refused_change_and_a_failed_reread_restore_the_saved_choice() {
        let registration = FakeRegistration::refusing(&[AutoStartState::Registered]);
        let result = reconcile_sign_in(&registration, false, true);
        assert!(result.run_at_logon);
        assert_eq!(result.problem, SignInProblem::MachineUnreadableAfterRefusal);
        assert_eq!(
            registration
                .read_count
                .load(std::sync::atomic::Ordering::SeqCst),
            2
        );
    }

    #[test]
    fn an_entry_for_another_copy_is_not_this_copy_starting_at_sign_in() {
        let registration = FakeRegistration::new(&[AutoStartState::RegisteredElsewhere]);
        let result = reconcile_sign_in(&registration, false, true);
        assert!(!result.run_at_logon);
        assert_eq!(*registration.changes.lock().unwrap(), vec![false]);
        assert_eq!(result.problem, SignInProblem::None);
    }
}
