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
}
