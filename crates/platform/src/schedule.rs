//! Registers and removes cleanup schedule tasks in Windows Task Scheduler.
//!
//! Cleanup schedules use their own task identity, separate from the sign-in startup
//! task in `startup.rs`. The task starts the program with `--run-schedule "<id>"`
//! so the program can run the chosen schedule once and return. Only sign-in and
//! interval triggers are registered here; low-memory monitoring runs only while the
//! program is open and is never a Task Scheduler trigger.
//!
//! Definitions and `schtasks` command lines are built by pure functions. Tests and
//! the probe supply a fake command runner or a runner-owned task name, so no test
//! touches a real Task Scheduler task.

use std::fs;
use std::path::PathBuf;

use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};

use crate::startup::{current_user_name, task_name_for, write_utf16_file, DEFAULT_TASK_NAME};
use crate::xml::escape_text;

/// The task name prefix reserved for cleanup schedules.
pub const CLEANUP_TASK_PREFIX: &str = "Norlith Cleaner Schedule";

const TASK_XML_NAMESPACE: &str = "http://schemas.microsoft.com/windows/2004/02/mit/task";

/// Builds a distinct, sanitized task name for one account and schedule.
///
/// A backslash in a task name means a folder to `schtasks`, so the domain is dropped
/// and characters that would read as a path or argument become a dash. The result
/// can never equal the sign-in startup task name.
pub fn cleanup_task_name_for(user_id: &str, schedule_id: &str) -> String {
    let account = user_id
        .rsplit_once('\\')
        .map_or(user_id, |(_, account)| account);
    let account = sanitize_task_component(account.trim());
    let account = if account.is_empty() {
        "account".to_string()
    } else {
        account
    };
    let id = sanitize_task_component(schedule_id.trim());
    let id = if id.is_empty() {
        "schedule".to_string()
    } else {
        id
    };

    format!("{CLEANUP_TASK_PREFIX} ({account}) [{id}]")
}

fn sanitize_task_component(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\\' | '/' | ':' | '"' | '<' | '>' | '|' | '?' | '*' => '-',
            other if other.is_control() => '-',
            other => other,
        })
        .collect()
}

/// The command-line arguments a registered cleanup task passes to the program.
pub fn schedule_launch_arguments(schedule_id: &str) -> String {
    format!("--run-schedule {}", quote_windows_argument(schedule_id))
}

fn quote_windows_argument(text: &str) -> String {
    let mut result = String::from("\"");
    let mut backslashes = 0usize;

    for character in text.chars() {
        match character {
            '\\' => {
                backslashes += 1;
                result.push('\\');
            }
            '"' => {
                for _ in 0..=backslashes {
                    result.push('\\');
                }
                result.push('"');
                backslashes = 0;
            }
            other => {
                backslashes = 0;
                result.push(other);
            }
        }
    }

    for _ in 0..backslashes {
        result.push('\\');
    }
    result.push('"');
    result
}

/// Writes the Task Scheduler definition for one enabled cleanup schedule.
///
/// The document is UTF-16 (the caller writes the bytes); every path and account is
/// escaped once, so an ampersand in a path cannot break the file. Disabled, invalid
/// and low-memory schedules are rejected rather than registered.
pub fn write_cleanup_task_definition(
    executable_path: &str,
    user_id: &str,
    schedule: &CleanupSchedule,
) -> Result<String, String> {
    if !schedule.enabled {
        return Err(format!(
            "Cleanup schedule {} is disabled. Enable it before registering a task.",
            schedule.id
        ));
    }

    schedule
        .validate()
        .map_err(|error| format!("Cleanup schedule {} is not valid: {error}", schedule.id))?;

    let repetition = match schedule.trigger {
        ScheduleTrigger::SignIn => String::new(),
        ScheduleTrigger::Interval { minutes } => format!(
            "      <Repetition>\r\n\
        <Interval>PT{minutes}M</Interval>\r\n\
        <StopAtDurationEnd>false</StopAtDurationEnd>\r\n\
      </Repetition>\r\n"
        ),
        ScheduleTrigger::LowMemory { .. } => {
            return Err(
                "A low-memory schedule cannot be registered with Task Scheduler.".to_string(),
            );
        }
    };

    let executable = escape_text(executable_path);
    let user = escape_text(user_id);
    let arguments = escape_text(&schedule_launch_arguments(&schedule.id));
    let description = escape_text(&format!(
        "Runs the Norlith Cleaner schedule \"{}\" for this account.",
        schedule.name
    ));

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"{TASK_XML_NAMESPACE}\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>{description}</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>\r\n\
      <UserId>{user}</UserId>\r\n\
{repetition}\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <UserId>{user}</UserId>\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>HighestAvailable</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>{executable}</Command>\r\n\
      <Arguments>{arguments}</Arguments>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    ))
}

/// The result of one `schtasks.exe` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSchedulerOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl TaskSchedulerOutput {
    pub fn succeeded(&self) -> bool {
        self.exit_code == 0
    }

    pub fn describe(&self) -> String {
        let text = format!("{} {}", self.stderr, self.stdout);
        let trimmed = text.trim();

        if trimmed.is_empty() {
            format!("schtasks exited with code {}.", self.exit_code)
        } else {
            trimmed.to_string()
        }
    }
}

/// A cleanup schedule task ready to register or remove.
pub struct CleanupTaskRegistration {
    task_name: String,
    definition: String,
}

impl CleanupTaskRegistration {
    /// Builds a registration from an executable path, an account and a schedule.
    ///
    /// `task_name` overrides the derived name for a test or probe fixture; it must
    /// still use the cleanup task prefix and never collide with the sign-in task.
    pub fn new(
        executable_path: impl Into<String>,
        user_id: impl Into<String>,
        schedule: &CleanupSchedule,
        task_name: Option<&str>,
    ) -> Result<Self, String> {
        let executable_path = executable_path.into();
        let user_id = user_id.into();
        let task_name = match task_name {
            Some(name) => validate_cleanup_task_name(name, &user_id)?,
            None => validate_cleanup_task_name(
                &cleanup_task_name_for(&user_id, &schedule.id),
                &user_id,
            )?,
        };
        let definition = write_cleanup_task_definition(&executable_path, &user_id, schedule)?;

        Ok(Self {
            task_name,
            definition,
        })
    }

    /// Builds a registration for the program that is running now.
    pub fn for_current_process(
        schedule: &CleanupSchedule,
        task_name: Option<&str>,
    ) -> Result<Self, String> {
        let process_path = std::env::current_exe()
            .map_err(|_| "The path of the running program could not be determined.".to_string())?;
        let user = current_user_name()
            .ok_or_else(|| "The current account name could not be read.".to_string())?;

        Self::new(
            process_path.to_string_lossy().to_string(),
            user,
            schedule,
            task_name,
        )
    }

    pub fn task_name(&self) -> &str {
        &self.task_name
    }

    pub fn definition(&self) -> &str {
        &self.definition
    }

    /// Registers the task through `schtasks.exe`.
    pub fn register(&self) -> Result<(), String> {
        self.register_with(|arguments| run_schtasks(arguments))
    }

    /// Registers the task through an injected command runner, for tests and fixtures.
    pub fn register_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
    {
        let definition_path = temp_definition_path();

        if let Err(error) = write_utf16_file(&definition_path, &self.definition) {
            return Err(format!(
                "The cleanup task's definition could not be written to a temporary file. {error}"
            ));
        }

        let definition_text = definition_path.to_string_lossy().to_string();
        let created = run(&[
            "/Create",
            "/TN",
            &self.task_name,
            "/XML",
            &definition_text,
            "/F",
        ]);
        let _ = fs::remove_file(&definition_path);
        let created = created?;

        if !created.succeeded() {
            return Err(format!(
                "The cleanup task could not be created. {}",
                created.describe()
            ));
        }

        Ok(())
    }

    /// Removes the task through `schtasks.exe`.
    pub fn unregister(&self) -> Result<(), String> {
        self.unregister_with(|arguments| run_schtasks(arguments))
    }

    /// Removes the task through an injected command runner, for tests and fixtures.
    pub fn unregister_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
    {
        delete_cleanup_task_with(&self.task_name, &mut run)
    }
}

/// Removes a cleanup task by name after checking that the name is a cleanup task.
pub struct CleanupTaskRemoval {
    task_name: String,
}

impl CleanupTaskRemoval {
    pub fn new(task_name: impl Into<String>, user_id: &str) -> Result<Self, String> {
        let task_name = validate_cleanup_task_name(&task_name.into(), user_id)?;
        Ok(Self { task_name })
    }

    pub fn task_name(&self) -> &str {
        &self.task_name
    }

    pub fn unregister(&self) -> Result<(), String> {
        self.unregister_with(|arguments| run_schtasks(arguments))
    }

    pub fn unregister_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
    {
        delete_cleanup_task_with(&self.task_name, &mut run)
    }
}

/// Removes one cleanup task without needing its full schedule definition.
pub fn unregister_cleanup_task(task_name: &str, user_id: &str) -> Result<(), String> {
    CleanupTaskRemoval::new(task_name, user_id)?.unregister()
}

fn delete_cleanup_task_with<F>(task_name: &str, run: &mut F) -> Result<(), String>
where
    F: FnMut(&[&str]) -> Result<TaskSchedulerOutput, String>,
{
    let deleted = run(&["/Delete", "/TN", task_name, "/F"])?;

    if !deleted.succeeded() {
        return Err(format!(
            "The cleanup task could not be removed. {}",
            deleted.describe()
        ));
    }

    Ok(())
}

fn validate_cleanup_task_name(task_name: &str, user_id: &str) -> Result<String, String> {
    let trimmed = task_name.trim();
    if trimmed.is_empty() {
        return Err("A cleanup task needs a task name.".to_string());
    }

    if trimmed.contains(['\\', '/', '"']) {
        return Err("A cleanup task name cannot contain a backslash, slash or quote.".to_string());
    }

    let lowercase = trimmed.to_ascii_lowercase();
    let sign_in_name = task_name_for(user_id).to_ascii_lowercase();
    if lowercase == DEFAULT_TASK_NAME.to_ascii_lowercase()
        || lowercase == sign_in_name
        || lowercase.starts_with("norlith cleaner (")
    {
        return Err(format!(
            "The task name \"{trimmed}\" belongs to Norlith Cleaner's sign-in task and \
             cannot be used for a cleanup schedule."
        ));
    }

    let prefix = CLEANUP_TASK_PREFIX.to_ascii_lowercase();
    if !lowercase.starts_with(&prefix) {
        return Err(format!(
            "Cleanup task names must start with \"{CLEANUP_TASK_PREFIX}\"."
        ));
    }

    Ok(trimmed.to_string())
}

fn run_schtasks(arguments: &[&str]) -> Result<TaskSchedulerOutput, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new("schtasks.exe")
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("The Task Scheduler command could not be run. {error}"))?;

    Ok(TaskSchedulerOutput {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

fn temp_definition_path() -> PathBuf {
    std::env::temp_dir().join(format!("norlith-schedule-{}.xml", unique_token()))
}

fn unique_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;

    format!("{nanos:016x}{pid:08x}{count:08x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::operations::MemoryOperation;

    fn enabled_schedule(trigger: ScheduleTrigger) -> CleanupSchedule {
        let mut schedule = CleanupSchedule::new(
            "nightly",
            "Nightly cleanup",
            trigger,
            vec![MemoryOperation::WorkingSets],
        );
        schedule.enabled = true;
        schedule
    }

    fn ok_output() -> TaskSchedulerOutput {
        TaskSchedulerOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    #[test]
    fn cleanup_task_names_are_distinct_from_the_sign_in_task_and_sanitized() {
        let name = cleanup_task_name_for("PC\\jdoe", "nightly");
        assert_eq!(name, "Norlith Cleaner Schedule (jdoe) [nightly]");
        assert_ne!(name, task_name_for("PC\\jdoe"));
        assert_eq!(
            cleanup_task_name_for("CONTOSO\\a/b:c", "night/run"),
            "Norlith Cleaner Schedule (a-b-c) [night-run]"
        );
        assert_eq!(
            cleanup_task_name_for("solo", ""),
            "Norlith Cleaner Schedule (solo) [schedule]"
        );
    }

    #[test]
    fn sign_in_and_foreign_task_names_are_refused_for_cleanup_schedules() {
        assert!(validate_cleanup_task_name("Norlith Cleaner", "PC\\jdoe").is_err());
        assert!(validate_cleanup_task_name("Norlith Cleaner (jdoe)", "PC\\jdoe").is_err());
        assert!(validate_cleanup_task_name("Other Task", "PC\\jdoe").is_err());
        assert!(validate_cleanup_task_name("Norlith Cleaner Schedule A\\B", "PC\\jdoe").is_err());
        assert!(validate_cleanup_task_name("Norlith Cleaner Schedule Probe 1", "PC\\jdoe").is_ok());
        assert!(CleanupTaskRemoval::new("Norlith Cleaner (jdoe)", "PC\\jdoe").is_err());
    }

    #[test]
    fn definitions_escape_paths_and_carry_trigger_and_arguments() {
        let mut interval = enabled_schedule(ScheduleTrigger::Interval { minutes: 30 });
        interval.id = "night/ly".to_string();
        interval.name = "Nightly & quick".to_string();
        let xml = write_cleanup_task_definition(
            "C:\\Program Files\\R&D\\<Clean>\\NorlithCleaner.exe",
            "PC\\jdoe",
            &interval,
        )
        .unwrap();

        assert!(xml.contains("R&amp;D"));
        assert!(xml.contains("&lt;Clean&gt;"));
        assert!(xml.contains("Nightly &amp; quick"));
        assert!(xml.contains("<Interval>PT30M</Interval>"));
        assert!(xml.contains("<StopAtDurationEnd>false</StopAtDurationEnd>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<UserId>PC\\jdoe</UserId>"));
        assert!(xml.contains("--run-schedule \"night/ly\""));

        let sign_in = enabled_schedule(ScheduleTrigger::SignIn);
        let xml =
            write_cleanup_task_definition("C:\\Apps\\NorlithCleaner.exe", "PC\\jdoe", &sign_in)
                .unwrap();
        assert!(xml.contains("<LogonTrigger>"));
        assert!(!xml.contains("<Repetition>"));
        assert!(xml.contains("--run-schedule \"nightly\""));
    }

    #[test]
    fn disabled_invalid_and_low_memory_schedules_are_not_registered() {
        let mut disabled = enabled_schedule(ScheduleTrigger::SignIn);
        disabled.enabled = false;
        assert!(write_cleanup_task_definition(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &disabled
        )
        .is_err());
        assert!(CleanupTaskRegistration::new(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &disabled,
            None
        )
        .is_err());

        let mut empty_id = enabled_schedule(ScheduleTrigger::SignIn);
        empty_id.id = "  ".to_string();
        assert!(write_cleanup_task_definition(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &empty_id
        )
        .is_err());

        let low_memory = enabled_schedule(ScheduleTrigger::LowMemory {
            threshold_percent: 80.0,
        });
        assert!(write_cleanup_task_definition(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &low_memory
        )
        .is_err());
    }

    #[test]
    fn launch_arguments_quote_ids_and_backslashes() {
        assert_eq!(
            schedule_launch_arguments("nightly"),
            "--run-schedule \"nightly\""
        );
        assert_eq!(
            schedule_launch_arguments("with space"),
            "--run-schedule \"with space\""
        );
        assert_eq!(quote_windows_argument("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_windows_argument("a\\"), "\"a\\\\\"");
    }

    #[test]
    fn registering_uses_schtasks_create_with_a_utf16_definition_and_no_real_task() {
        let schedule = enabled_schedule(ScheduleTrigger::SignIn);
        let fixture_name = format!("Norlith Cleaner Schedule Probe {}", unique_token());
        let registration = CleanupTaskRegistration::new(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &schedule,
            Some(&fixture_name),
        )
        .unwrap();

        let mut calls: Vec<Vec<String>> = Vec::new();
        let mut seen_bytes: Vec<u8> = Vec::new();
        let mut definition_path = String::new();

        registration
            .register_with(|arguments| {
                calls.push(arguments.iter().map(|value| value.to_string()).collect());
                if let Some(path) = arguments.get(4) {
                    definition_path = (*path).to_string();
                    seen_bytes = fs::read(*path).unwrap();
                }
                Ok(ok_output())
            })
            .unwrap();

        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0][0], "/Create");
        assert_eq!(calls[0][1], "/TN");
        assert_eq!(calls[0][2], fixture_name);
        assert_eq!(calls[0][3], "/XML");
        assert_eq!(calls[0][5], "/F");
        assert_eq!(&seen_bytes[..2], &[0xFF, 0xFE]);
        assert!(!std::path::Path::new(&definition_path).exists());
        assert_eq!(registration.task_name(), fixture_name);
        assert!(registration.definition().contains("<LogonTrigger>"));
    }

    #[test]
    fn registering_and_removing_show_schtasks_failures() {
        let schedule = enabled_schedule(ScheduleTrigger::Interval { minutes: 15 });
        let registration = CleanupTaskRegistration::new(
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            &schedule,
            Some("Norlith Cleaner Schedule Fixture"),
        )
        .unwrap();

        let failed = registration.register_with(|_| {
            Ok(TaskSchedulerOutput {
                exit_code: 5,
                stdout: String::new(),
                stderr: "Access is denied.".to_string(),
            })
        });
        assert!(failed.unwrap_err().contains("Access is denied."));

        let mut calls: Vec<Vec<String>> = Vec::new();
        registration
            .unregister_with(|arguments| {
                calls.push(arguments.iter().map(|value| value.to_string()).collect());
                Ok(ok_output())
            })
            .unwrap();
        assert_eq!(
            calls[0],
            vec![
                "/Delete".to_string(),
                "/TN".to_string(),
                "Norlith Cleaner Schedule Fixture".to_string(),
                "/F".to_string()
            ]
        );

        let removal =
            CleanupTaskRemoval::new("Norlith Cleaner Schedule Fixture", "PC\\jdoe").unwrap();
        let failed = removal.unregister_with(|_| {
            Ok(TaskSchedulerOutput {
                exit_code: 1,
                stdout: "task not found".to_string(),
                stderr: String::new(),
            })
        });
        assert!(failed.unwrap_err().contains("task not found"));
    }
}
