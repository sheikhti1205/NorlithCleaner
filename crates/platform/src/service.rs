//! Installs, removes and controls the optional pre-sign-in recorder service
//! through `sc.exe`, with injected command execution for tests.
//!
//! The service runs the same executable in `--service` mode under the
//! LocalService account and writes machine-wide totals only. Registration and
//! removal are admin actions; ordinary startup leaves the service untouched
//! unless the owner explicitly enables it.

use std::process::Command;

/// Windows service name (no spaces so scripts and sc.exe query are simple).
pub const SERVICE_NAME: &str = "NorlithCleanerRecorder";
/// Visible service display name.
pub const SERVICE_DISPLAY_NAME: &str = "Norlith Cleaner Recorder";
/// Account the recorder service runs under.
pub const SERVICE_ACCOUNT: &str = r"NT AUTHORITY\LocalService";
/// Command-line switch that starts the executable in service-host mode.
pub const SERVICE_ARGUMENT: &str = "--service";

/// One `sc.exe` invocation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceCommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ServiceCommandOutput {
    /// Short human failure detail from stderr/stdout or the exit code.
    pub fn failure_detail(&self) -> String {
        let stderr = self.stderr.trim();
        if !stderr.is_empty() {
            return stderr.to_string();
        }
        let stdout = self.stdout.trim();
        if !stdout.is_empty() {
            return stdout.to_string();
        }
        format!("sc.exe exited with code {}.", self.exit_code)
    }
}

/// Readback state reported by `sc.exe query`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    StartPending,
    StopPending,
    Paused,
    Unknown,
}

impl ServiceState {
    pub fn label(self) -> &'static str {
        match self {
            ServiceState::Running => "Running",
            ServiceState::Stopped => "Stopped",
            ServiceState::StartPending => "Starting",
            ServiceState::StopPending => "Stopping",
            ServiceState::Paused => "Paused",
            ServiceState::Unknown => "Unknown",
        }
    }
}

/// Extracts the executable path from an `sc.exe qc` `BINARY_PATH_NAME` value.
pub fn service_executable_from_binary_path(binary_path: &str) -> Option<String> {
    let trimmed = binary_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let executable = rest[..end].trim();
        return (!executable.is_empty()).then(|| executable.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(position) = lower.find(" --service") {
        let executable = trimmed[..position].trim();
        return (!executable.is_empty()).then(|| executable.to_string());
    }
    trimmed
        .split_whitespace()
        .next()
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

fn normalized_windows_path(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_start_matches("\\\\?\\")
        .to_ascii_lowercase()
}

fn same_windows_path(left: &str, right: &str) -> bool {
    normalized_windows_path(left) == normalized_windows_path(right)
}

/// Explains why an in-app update must not be offered while the optional boot
/// recorder is registered, or returns `None` when no recorder registration
/// exists. Until the active-recorder coordination gate is proven, any
/// registration (including a stopped one), an unreadable registration or a
/// registration pointing at a different executable blocks in-app Download and
/// Install; About offers View releases and explicit recorder maintenance instead.
pub fn update_install_blocker_reason(
    state: Option<ServiceState>,
    registered_binary_path: Option<&str>,
    current_executable: &str,
) -> Option<String> {
    let binary_path = registered_binary_path?;
    let Some(registered_executable) = service_executable_from_binary_path(binary_path) else {
        return Some(
            "The boot recorder registration could not be read safely. In-app updates stay off until you correct or remove it in Settings > Data & maintenance, or use View releases for a manual update."
                .to_string(),
        );
    };
    if !same_windows_path(&registered_executable, current_executable) {
        return Some(format!(
            "The boot recorder is registered to a different program path ({registered_executable}). In-app updates stay off until you correct or remove that registration in Settings > Data & maintenance, or run the registered copy."
        ));
    }
    match state {
        Some(ServiceState::Running)
        | Some(ServiceState::StartPending)
        | Some(ServiceState::StopPending)
        | Some(ServiceState::Paused) => Some(
            "The boot recorder is active. In-app updates stay off while it is registered; stop and remove its registration in Settings > Data & maintenance, or use View releases for a manual update."
                .to_string(),
        ),
        Some(ServiceState::Stopped) => Some(
            "The boot recorder is registered but stopped. In-app updates stay off while it is registered; remove its registration in Settings > Data & maintenance (recorded data stays until you delete it), or use View releases for a manual update."
                .to_string(),
        ),
        Some(ServiceState::Unknown) | None => Some(
            "The boot recorder service state could not be confirmed. Open Settings > Data & maintenance to check or remove its registration before installing, or use View releases for a manual update."
                .to_string(),
        ),
    }
}

/// Parses the `BINARY_PATH_NAME` value from `sc.exe qc` output.
pub fn parse_service_binary_path(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        if !upper.starts_with("BINARY_PATH_NAME") {
            continue;
        }
        let (_, value) = trimmed.split_once(':')?;
        let value = value.trim();
        return (!value.is_empty()).then(|| value.to_string());
    }
    None
}

/// Command-line path passed to `sc.exe create binPath=`.
pub fn service_binary_path(executable_path: &str) -> String {
    format!("\"{}\" {SERVICE_ARGUMENT}", executable_path.trim())
}

/// Arguments for registering the service to start automatically at boot.
pub fn create_arguments(executable_path: &str, service_name: &str) -> Vec<String> {
    vec![
        "create".to_string(),
        service_name.to_string(),
        "binPath=".to_string(),
        service_binary_path(executable_path),
        "start=".to_string(),
        "auto".to_string(),
        "obj=".to_string(),
        SERVICE_ACCOUNT.to_string(),
        "DisplayName=".to_string(),
        SERVICE_DISPLAY_NAME.to_string(),
    ]
}

/// Parses the `STATE` line of `sc.exe query`.
pub fn parse_service_state(output: &str) -> ServiceState {
    for line in output.lines() {
        let upper = line.to_ascii_uppercase();
        if !upper.contains("STATE") || !line.contains(':') {
            continue;
        }
        if upper.contains("RUNNING") {
            return ServiceState::Running;
        }
        if upper.contains("START_PENDING") {
            return ServiceState::StartPending;
        }
        if upper.contains("STOP_PENDING") {
            return ServiceState::StopPending;
        }
        if upper.contains("STOPPED") {
            return ServiceState::Stopped;
        }
        if upper.contains("PAUSED") {
            return ServiceState::Paused;
        }
    }
    ServiceState::Unknown
}

/// Registration handle for the recorder service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRegistration {
    service_name: String,
    executable_path: String,
}

impl ServiceRegistration {
    pub fn new(executable_path: impl Into<String>, service_name: Option<&str>) -> Self {
        Self {
            service_name: service_name
                .map(str::to_string)
                .unwrap_or_else(|| SERVICE_NAME.to_string()),
            executable_path: executable_path.into(),
        }
    }

    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    /// Registers the service as automatic under LocalService.
    pub fn register(&self) -> Result<(), String> {
        self.register_with(|arguments| run_sc(arguments))
    }

    pub fn register_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = create_arguments(&self.executable_path, &self.service_name);
        expect_success(run(&arguments)?, "register the recorder service")
    }

    /// Removes the service registration without touching the machine log.
    pub fn unregister(&self) -> Result<(), String> {
        self.unregister_with(|arguments| run_sc(arguments))
    }

    pub fn unregister_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["delete".to_string(), self.service_name.clone()];
        expect_success(run(&arguments)?, "remove the recorder service registration")
    }

    pub fn start(&self) -> Result<(), String> {
        self.start_with(|arguments| run_sc(arguments))
    }

    pub fn start_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["start".to_string(), self.service_name.clone()];
        expect_success(run(&arguments)?, "start the recorder service")
    }

    pub fn stop(&self) -> Result<(), String> {
        self.stop_with(|arguments| run_sc(arguments))
    }

    pub fn stop_with<F>(&self, mut run: F) -> Result<(), String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["stop".to_string(), self.service_name.clone()];
        expect_success(run(&arguments)?, "stop the recorder service")
    }

    pub fn query(&self) -> Result<ServiceState, String> {
        self.query_with(|arguments| run_sc(arguments))
    }

    /// Stops the service when it is registered; returns whether it was found.
    pub fn stop_if_registered(&self) -> Result<bool, String> {
        if self.query_optional()?.is_none() {
            return Ok(false);
        }
        self.stop()?;
        Ok(true)
    }

    /// Reads the service state, returning `Ok(None)` when the service is not
    /// registered (sc.exe error 1060). Other failures stay errors.
    pub fn query_optional(&self) -> Result<Option<ServiceState>, String> {
        self.query_optional_with(|arguments| run_sc(arguments))
    }

    pub fn query_optional_with<F>(&self, mut run: F) -> Result<Option<ServiceState>, String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["query".to_string(), self.service_name.clone()];
        let output = run(&arguments)?;
        if output.exit_code == 0 {
            return Ok(Some(parse_service_state(&output.stdout)));
        }
        let combined = format!("{}\n{}", output.stdout, output.stderr);
        if output.exit_code == 1060 || combined.contains("1060") {
            return Ok(None);
        }
        Err(format!(
            "Could not read the recorder service state: {}",
            output.failure_detail()
        ))
    }

    pub fn query_with<F>(&self, mut run: F) -> Result<ServiceState, String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["query".to_string(), self.service_name.clone()];
        let output = run(&arguments)?;
        if output.exit_code != 0 {
            return Err(format!(
                "Could not read the recorder service state: {}",
                output.failure_detail()
            ));
        }
        Ok(parse_service_state(&output.stdout))
    }

    /// Reads the registered `BINARY_PATH_NAME`, returning `Ok(None)` when the
    /// service is not registered (sc.exe error 1060). Other failures stay errors.
    pub fn query_binary_path_optional(&self) -> Result<Option<String>, String> {
        self.query_binary_path_optional_with(|arguments| run_sc(arguments))
    }

    pub fn query_binary_path_optional_with<F>(&self, mut run: F) -> Result<Option<String>, String>
    where
        F: FnMut(&[String]) -> Result<ServiceCommandOutput, String>,
    {
        let arguments = vec!["qc".to_string(), self.service_name.clone()];
        let output = run(&arguments)?;
        if output.exit_code != 0 {
            let combined = format!("{}\n{}", output.stdout, output.stderr);
            if output.exit_code == 1060 || combined.contains("1060") {
                return Ok(None);
            }
            return Err(format!(
                "Could not read the recorder service registration: {}",
                output.failure_detail()
            ));
        }
        match parse_service_binary_path(&output.stdout) {
            Some(path) => Ok(Some(path)),
            None => Err("The recorder service registration has no binary path.".to_string()),
        }
    }

    /// Inventories the recorder registration and state before offering an
    /// in-app update. Returns the blocking explanation when the recorder is
    /// active, unknown, or registered to a different executable path.
    pub fn update_install_blocker(&self) -> Result<Option<String>, String> {
        let binary_path = self.query_binary_path_optional()?;
        if binary_path.is_none() {
            return Ok(None);
        }
        let state = self.query_optional()?;
        Ok(update_install_blocker_reason(
            state,
            binary_path.as_deref(),
            &self.executable_path,
        ))
    }
}

fn expect_success(output: ServiceCommandOutput, action: &str) -> Result<(), String> {
    if output.exit_code == 0 {
        Ok(())
    } else {
        Err(format!("Could not {action}: {}", output.failure_detail()))
    }
}

fn run_sc(arguments: &[String]) -> Result<ServiceCommandOutput, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("sc.exe")
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("sc.exe could not be started: {error}"))?;
    Ok(ServiceCommandOutput {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> ServiceCommandOutput {
        ServiceCommandOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    #[test]
    fn create_arguments_register_auto_service_with_quoted_path_and_account() {
        let args = create_arguments(
            r"C:\Program Files\Norlith Cleaner\NorlithCleaner.exe",
            SERVICE_NAME,
        );
        assert_eq!(args[0], "create");
        assert_eq!(args[1], "NorlithCleanerRecorder");
        assert!(args.windows(2).any(|pair| pair
            == [
                "binPath=",
                "\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service"
            ]));
        assert!(args.windows(2).any(|pair| pair == ["start=", "auto"]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["obj=", r"NT AUTHORITY\LocalService"]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["DisplayName=", "Norlith Cleaner Recorder"]));
        assert_eq!(
            service_binary_path(r"C:\Tools\NorlithCleaner.exe"),
            "\"C:\\Tools\\NorlithCleaner.exe\" --service"
        );
    }

    #[test]
    fn registration_methods_send_expected_sc_commands() {
        let registration = ServiceRegistration::new(r"C:\Tools\NorlithCleaner.exe", None);
        let mut seen: Vec<Vec<String>> = Vec::new();
        registration
            .register_with(|args| {
                seen.push(args.to_vec());
                Ok(ok())
            })
            .unwrap();
        registration
            .unregister_with(|args| {
                seen.push(args.to_vec());
                Ok(ok())
            })
            .unwrap();
        registration
            .start_with(|args| {
                seen.push(args.to_vec());
                Ok(ok())
            })
            .unwrap();
        registration
            .stop_with(|args| {
                seen.push(args.to_vec());
                Ok(ok())
            })
            .unwrap();
        assert_eq!(seen[0][0], "create");
        assert_eq!(seen[1], vec!["delete", SERVICE_NAME]);
        assert_eq!(seen[2], vec!["start", SERVICE_NAME]);
        assert_eq!(seen[3], vec!["stop", SERVICE_NAME]);
    }

    #[test]
    fn service_errors_include_output_and_exit_code() {
        let registration = ServiceRegistration::new(r"C:\Tools\NorlithCleaner.exe", None);
        let error = registration
            .register_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 5,
                    stdout: String::new(),
                    stderr: "Access is denied.".to_string(),
                })
            })
            .unwrap_err();
        assert!(error.contains("Access is denied."));
        let error = registration
            .unregister_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 1060,
                    stdout: String::new(),
                    stderr: String::new(),
                })
            })
            .unwrap_err();
        assert!(error.contains("1060"));
    }

    #[test]
    fn query_parses_sc_states_and_failures() {
        let running = "SERVICE_NAME: NorlithCleanerRecorder\n        TYPE               : 10  WIN32_OWN_PROCESS\n        STATE              : 4  RUNNING\n";
        assert_eq!(parse_service_state(running), ServiceState::Running);
        let stopped = "        STATE              : 1  STOPPED\n";
        assert_eq!(parse_service_state(stopped), ServiceState::Stopped);
        let pending = "        STATE              : 2  START_PENDING\n";
        assert_eq!(parse_service_state(pending), ServiceState::StartPending);
        assert_eq!(parse_service_state(""), ServiceState::Unknown);
        let registration = ServiceRegistration::new(r"C:\Tools\NorlithCleaner.exe", None);
        let state = registration
            .query_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 0,
                    stdout: running.to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap();
        assert_eq!(state, ServiceState::Running);
        let error = registration
            .query_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 1060,
                    stdout: "The specified service does not exist".to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap_err();
        assert!(error.contains("does not exist"));
        assert_eq!(registration.query_optional().ok().flatten(), None);
    }

    #[test]
    fn optional_query_reports_missing_and_errors_separately() {
        let registration = ServiceRegistration::new(r"C:\Tools\NorlithCleaner.exe", None);
        let missing = registration
            .query_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 1060,
                    stdout: "The specified service does not exist as an installed service."
                        .to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap();
        assert_eq!(missing, None);
        let running = registration
            .query_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 0,
                    stdout: "        STATE              : 4  RUNNING\n".to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap();
        assert_eq!(running, Some(ServiceState::Running));
        let denied = registration
            .query_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 5,
                    stdout: String::new(),
                    stderr: "Access is denied.".to_string(),
                })
            })
            .unwrap_err();
        assert!(denied.contains("Access is denied."));
    }

    #[test]
    fn binary_path_parsing_reads_quoted_registration_and_refuses_missing() {
        let qc = "SERVICE_NAME: NorlithCleanerRecorder\n        TYPE               : 10  WIN32_OWN_PROCESS\n        BINARY_PATH_NAME   : \"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service\n        LOAD_ORDER_GROUP   :\n";
        assert_eq!(
            parse_service_binary_path(qc).as_deref(),
            Some("\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service")
        );
        assert_eq!(
            service_executable_from_binary_path(
                "\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service"
            )
            .as_deref(),
            Some("C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe")
        );
        assert_eq!(
            service_executable_from_binary_path("C:\\Tools\\NorlithCleaner.exe --service")
                .as_deref(),
            Some("C:\\Tools\\NorlithCleaner.exe")
        );
        assert_eq!(service_executable_from_binary_path("  "), None);
        assert_eq!(parse_service_binary_path("        TYPE : 10\n"), None);

        let registration = ServiceRegistration::new(r"C:\Tools\NorlithCleaner.exe", None);
        let missing = registration
            .query_binary_path_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 1060,
                    stdout: "The specified service does not exist as an installed service."
                        .to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap();
        assert_eq!(missing, None);
        let found = registration
            .query_binary_path_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 0,
                    stdout: qc.to_string(),
                    stderr: String::new(),
                })
            })
            .unwrap();
        assert_eq!(
            found.as_deref(),
            Some("\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service")
        );
        let denied = registration
            .query_binary_path_optional_with(|_| {
                Ok(ServiceCommandOutput {
                    exit_code: 5,
                    stdout: String::new(),
                    stderr: "Access is denied.".to_string(),
                })
            })
            .unwrap_err();
        assert!(denied.contains("Access is denied."));
    }

    #[test]
    fn update_install_blocker_requires_no_recorder_registration() {
        let current = r"C:\Program Files\Norlith Cleaner\NorlithCleaner.exe";
        let registered = "\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\" --service";
        assert_eq!(
            update_install_blocker_reason(None, None, current),
            None,
            "absent recorder must not block updates"
        );
        for state in [
            ServiceState::Running,
            ServiceState::StartPending,
            ServiceState::StopPending,
            ServiceState::Paused,
            ServiceState::Stopped,
            ServiceState::Unknown,
        ] {
            let reason = update_install_blocker_reason(Some(state), Some(registered), current)
                .expect("any recorder registration blocks the in-app offer");
            assert!(reason.contains("Settings > Data & maintenance"));
            assert!(reason.contains("View releases"));
        }
        let stopped =
            update_install_blocker_reason(Some(ServiceState::Stopped), Some(registered), current)
                .unwrap();
        assert!(stopped.contains("registered but stopped"));
        assert!(stopped.contains("recorded data stays"));
        let other = update_install_blocker_reason(
            Some(ServiceState::Stopped),
            Some("\"C:\\Other\\NorlithCleaner.exe\" --service"),
            current,
        )
        .expect("a registration pointing elsewhere blocks the offer");
        assert!(other.contains("different program path"));
        let unreadable =
            update_install_blocker_reason(Some(ServiceState::Stopped), Some("\"\""), current)
                .expect("an unreadable registration blocks the offer");
        assert!(unreadable.contains("could not be read safely"));
        // Matching paths are checked case-insensitively and tolerate slashes.
        let matched = update_install_blocker_reason(
            Some(ServiceState::Running),
            Some("\"c:/program files/norlith cleaner/NORLITHCLEANER.EXE\" --service"),
            current,
        )
        .expect("same-path active recorder is still blocked by the coordination gate");
        assert!(matched.contains("active"));
        assert!(
            !matched.contains("different program path"),
            "matching path must not be reported as a path mismatch"
        );
    }
}
