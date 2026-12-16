//! Registers the program to start at sign-in through a Task Scheduler task that runs with
//! the highest privileges the user has.
//!
//! A logon task is used rather than a Run key because a Run key entry cannot request
//! elevation: it would raise a consent prompt every time the user signed in, which is
//! exactly what this product promised not to do. A task with RunLevel=HighestAvailable
//! starts elevated with no prompt at all.
//!
//! Task Scheduler has one namespace for the whole machine, so there is one task per
//! account and its name carries the account. Two people who share a computer therefore
//! each keep their own entry, and turning it off for one of them cannot remove the other's.

use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use norlith_core::startup::{AutoStartRegistration, AutoStartState};

use crate::xml::{escape_text, parse};

/// The name the task is built from in Task Scheduler.
pub const DEFAULT_TASK_NAME: &str = "Norlith Cleaner";

const TASK_XML_NAMESPACE: &str = "http://schemas.microsoft.com/windows/2004/02/mit/task";

/// Builds the task name for one account.
///
/// A backslash in a task name means a folder to `schtasks`, so the domain is dropped
/// and anything that would be read as a path or an argument becomes a dash. The account
/// part is what has to be unique on one machine.
pub fn task_name_for(user_id: &str) -> String {
    let account = match user_id.rsplit_once('\\') {
        Some((_, account)) => account,
        None => user_id,
    };

    let cleaned: String = account
        .chars()
        .map(|character| {
            match character {
                '\\' | '/' | ':' | '"' | '<' | '>' | '|' | '?' | '*' => '-',
                other => other,
            }
        })
        .collect();

    format!("{DEFAULT_TASK_NAME} ({cleaned})")
}

/// Writes the definition for a sign-in trigger that runs the program as the user, with
/// the highest privileges the user has.
///
/// The document is UTF-16 (the caller writes the bytes); every path and account is escaped
/// once by the text helpers, so an ampersand in a path cannot break the file.
pub fn write_task_definition(executable_path: &str, user_id: &str) -> String {
    let executable = escape_text(executable_path);
    let user = escape_text(user_id);

    format!(
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"{TASK_XML_NAMESPACE}\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>Starts Norlith Cleaner when this account signs in.</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>\r\n\
      <UserId>{user}</UserId>\r\n\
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
    <StartWhenAvailable>false</StartWhenAvailable>\r\n\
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
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

/// Registers the program to start at sign-in through a task that runs with the highest
/// privileges the user has.
pub struct WindowsAutoStartRegistration {
    task_name: String,
    executable_path: String,
    user_id: String,
    account_sid: Mutex<Option<Option<String>>>,
}

impl WindowsAutoStartRegistration {
    /// Creates a registration for the program at `executable_path`.
    pub fn new(
        executable_path: impl Into<String>,
        user_id: impl Into<String>,
        task_name: Option<&str>,
    ) -> Self {
        let user_id = user_id.into();
        let task_name = task_name
            .map(str::to_string)
            .unwrap_or_else(|| task_name_for(&user_id));

        Self {
            task_name,
            executable_path: executable_path.into(),
            user_id,
            account_sid: Mutex::new(None),
        }
    }

    /// Creates a registration for the program that is running now, under the account that
    /// is running it.
    pub fn for_current_process(task_name: Option<&str>) -> Result<Self, String> {
        let process_path = std::env::current_exe()
            .map_err(|_| "The path of the running program could not be determined.".to_string())?;

        let user = current_user_name()
            .ok_or_else(|| "The current account name could not be read.".to_string())?;

        Ok(Self::new(
            process_path.to_string_lossy().to_string(),
            user,
            task_name,
        ))
    }

    /// The name the task is registered under.
    pub fn task_name(&self) -> &str {
        &self.task_name
    }

    fn points_at_this_program(&self, xml: &str) -> bool {
        let sid = self.account_sid();
        matches_definition(
            xml,
            &self.executable_path,
            &self.user_id,
            sid.as_deref(),
        )
    }

    /// The account's security identifier, or `None` when it cannot be resolved. Read once
    /// and cached: the account does not change while the process runs.
    fn account_sid(&self) -> Option<String> {
        let mut cached = self.account_sid.lock().unwrap();
        if let Some(value) = cached.as_ref() {
            return value.clone();
        }

        let value = lookup_account_sid(&self.user_id);
        *cached = Some(value.clone());
        value
    }

    /// Whether Task Scheduler has a file for this task, separating "nothing is registered"
    /// from "something is registered and could not be read".
    fn task_registration_exists(&self) -> Result<bool, String> {
        let path = task_file_path(&self.task_name)?;

        match fs::metadata(&path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!(
                "The sign-in task's state could not be checked. {error}"
            )),
        }
    }
}

impl AutoStartRegistration for WindowsAutoStartRegistration {
    fn get_state(&self) -> Result<AutoStartState, String> {
        let result = run_schtasks(&["/Query", "/TN", &self.task_name, "/XML"])?;

        if !result.succeeded() {
            // A missing task and a refused query both come back as a non-zero exit code,
            // and the message is localised, so the exit code cannot tell them apart. The
            // task file on disk is what separates "nothing is registered" from "something
            // is registered and could not be read".
            if self.task_registration_exists()? {
                return Err(format!(
                    "The sign-in task could not be read. {}",
                    describe(&result)
                ));
            }

            return Ok(AutoStartState::NotRegistered);
        }

        Ok(if self.points_at_this_program(&result.stdout) {
            AutoStartState::Registered
        } else {
            AutoStartState::RegisteredElsewhere
        })
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            let deleted = run_schtasks(&["/Delete", "/TN", &self.task_name, "/F"])?;

            if !deleted.succeeded() {
                // Not swallowing this: a refusal here means the task may still be there,
                // and reporting success would leave the toggle saying off while the
                // program went on starting at sign-in.
                return Err(format!(
                    "The sign-in task could not be removed. {}",
                    describe(&deleted)
                ));
            }

            return Ok(());
        }

        let definition_path = std::env::temp_dir()
            .join(format!("norlith-task-{}.xml", unique_token()));

        let definition = write_task_definition(&self.executable_path, &self.user_id);

        if let Err(error) = write_utf16_file(&definition_path, &definition) {
            return Err(format!(
                "The sign-in task's definition could not be written to a temporary file. {error}"
            ));
        }

        let definition_text = definition_path.to_string_lossy().to_string();
        let created = run_schtasks(&[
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
                "The sign-in task could not be created. {}",
                describe(&created)
            ));
        }

        Ok(())
    }
}

/// Whether a task definition starts this program, as this account, with the privileges the
/// setting promises.
///
/// Every comparison is against what the task would actually do rather than against the
/// bytes this program wrote, because Task Scheduler normalises a definition on the way in:
/// it stores one account as a security identifier and drops settings that equal their
/// default.
pub fn matches_definition(
    xml: &str,
    executable_path: &str,
    user_id: &str,
    account_sid: Option<&str>,
) -> bool {
    let Ok(document) = parse(xml) else {
        return false;
    };

    matches(
        document.value_in_section("Exec", "Command"),
        executable_path,
        true,
    ) && matches(
        document.value_in_section("Principal", "RunLevel"),
        "HighestAvailable",
        false,
    ) && names_this_account(
        document.value_in_section("Principal", "UserId"),
        user_id,
        account_sid,
    ) && names_this_account(
        document.value_in_section("LogonTrigger", "UserId"),
        user_id,
        account_sid,
    ) && enabled(document.value_in_section("LogonTrigger", "Enabled"))
        && enabled(document.value_in_section("Settings", "Enabled"))
}

/// Whether a task element names the account the setting is for. An account arrives in two
/// forms in one document: a security identifier on the principal and the account name on
/// the logon trigger.
fn names_this_account(value: Option<&str>, user_id: &str, account_sid: Option<&str>) -> bool {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return false;
    };

    if text.to_ascii_lowercase().starts_with("s-1-") {
        return account_sid
            .map(|sid| text.eq_ignore_ascii_case(sid))
            .unwrap_or(false);
    }

    // The account name alone is not accepted: a task registered for another machine's or
    // domain's account of the same short name would match.
    text.eq_ignore_ascii_case(user_id)
}

/// Whether the task is enabled, treating an absent element as enabled. Task Scheduler
/// drops every setting that equals its default, and Enabled defaults to true.
fn enabled(value: Option<&str>) -> bool {
    match value.map(str::trim) {
        None => true,
        Some(text) if text.is_empty() => true,
        Some(text) => text.eq_ignore_ascii_case("true"),
    }
}

fn matches(value: Option<&str>, expected: &str, trim_quotes: bool) -> bool {
    let Some(text) = value.filter(|text| !text.trim().is_empty()) else {
        return false;
    };

    let actual = if trim_quotes {
        text.trim_matches('"').trim()
    } else {
        text.trim()
    };
    let wanted = if trim_quotes {
        expected.trim_matches('"').trim()
    } else {
        expected.trim()
    };

    actual.eq_ignore_ascii_case(wanted)
}

struct SchtasksResult {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

impl SchtasksResult {
    fn succeeded(&self) -> bool {
        self.exit_code == 0
    }
}

fn describe(result: &SchtasksResult) -> String {
    let text = format!("{} {}", result.stderr, result.stdout);
    let trimmed = text.trim();

    if trimmed.is_empty() {
        format!("schtasks exited with code {}.", result.exit_code)
    } else {
        trimmed.to_string()
    }
}

fn run_schtasks(arguments: &[&str]) -> Result<SchtasksResult, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new("schtasks.exe")
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("The Task Scheduler command could not be run. {error}"))?;

    Ok(SchtasksResult {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

fn task_file_path(task_name: &str) -> Result<PathBuf, String> {
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));

    Ok(system_root.join("System32").join("Tasks").join(task_name))
}

/// Writes a document as UTF-16 little endian with a byte order mark, which is the shape
/// Task Scheduler reads.
pub fn write_utf16_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);

    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }

    fs::write(path, bytes)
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

/// The account name in DOMAIN\user form for the account running this process.
pub fn current_user_name() -> Option<String> {
    #[link(name = "secur32")]
    extern "system" {
        fn GetUserNameExW(name_format: u32, buffer: *mut u16, size: *mut u32) -> u8;
    }

    const NAME_SAM_COMPATIBLE: u32 = 2;

    let mut buffer = vec![0u16; 256];
    let mut size = buffer.len() as u32;

    let first = unsafe { GetUserNameExW(NAME_SAM_COMPATIBLE, buffer.as_mut_ptr(), &mut size) };
    if first == 0 {
        if size == 0 {
            return None;
        }
        buffer = vec![0u16; size as usize];
        let second =
            unsafe { GetUserNameExW(NAME_SAM_COMPATIBLE, buffer.as_mut_ptr(), &mut size) };
        if second == 0 {
            return None;
        }
    }

    let length = (size as usize).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..length]).trim().to_string();

    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Resolves an account name to its security identifier string, or `None` when it cannot be
/// resolved.
fn lookup_account_sid(user_id: &str) -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn LookupAccountNameW(
            system_name: *const u16,
            account_name: *const u16,
            sid: *mut c_void,
            sid_size: *mut u32,
            domain_name: *mut u16,
            domain_size: *mut u32,
            sid_type: *mut i32,
        ) -> i32;
        fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut *mut u16) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(pointer: *mut c_void) -> *mut c_void;
    }

    let account: Vec<u16> = user_id.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sid_size: u32 = 0;
    let mut domain_size: u32 = 0;
    let mut sid_type: i32 = 0;

    unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            account.as_ptr(),
            std::ptr::null_mut(),
            &mut sid_size,
            std::ptr::null_mut(),
            &mut domain_size,
            &mut sid_type,
        );
    }

    if sid_size == 0 {
        return None;
    }

    let mut sid = vec![0u8; sid_size as usize];
    let mut domain = vec![0u16; domain_size.max(1) as usize];

    let found = unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            account.as_ptr(),
            sid.as_mut_ptr() as *mut c_void,
            &mut sid_size,
            domain.as_mut_ptr(),
            &mut domain_size,
            &mut sid_type,
        )
    };

    if found == 0 {
        return None;
    }

    let mut string_sid: *mut u16 = std::ptr::null_mut();
    let converted =
        unsafe { ConvertSidToStringSidW(sid.as_mut_ptr() as *mut c_void, &mut string_sid) };

    if converted == 0 || string_sid.is_null() {
        return None;
    }

    let mut length = 0usize;
    unsafe {
        while *string_sid.add(length) != 0 {
            length += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(string_sid, length));
        LocalFree(string_sid as *mut c_void);
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_name_drops_the_domain_and_replaces_path_characters() {
        assert_eq!(task_name_for("PC\\jdoe"), "Norlith Cleaner (jdoe)");
        assert_eq!(task_name_for("CONTOSO\\a/b:c"), "Norlith Cleaner (a-b-c)");
        assert_eq!(task_name_for("solo"), "Norlith Cleaner (solo)");
    }

    #[test]
    fn the_definition_escapes_a_path_with_an_ampersand() {
        let text = write_task_definition(
            "C:\\Program Files\\R&D\\<Clean>\\NorlithCleaner.exe",
            "PC\\jdoe",
        );
        assert!(text.contains("R&amp;D"));
        assert!(text.contains("&lt;Clean&gt;"));
        assert!(!text.contains("R&D"));
        assert!(text.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(text.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(text.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(text.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(text.contains("<UserId>PC\\jdoe</UserId>"));
    }

    fn definition(user: &str, command: &str) -> String {
        write_task_definition(command, user)
    }

    #[test]
    fn a_fresh_definition_matches_its_own_program_and_account() {
        let xml = definition(
            "PC\\jdoe",
            "\"C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe\"",
        );
        assert!(matches_definition(
            &xml,
            "C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
    }

    #[test]
    fn matching_ignores_quotes_and_case() {
        let xml = definition("PC\\jdoe", "C:\\Apps\\NorlithCleaner.exe");
        assert!(matches_definition(
            &xml,
            "\"c:\\apps\\norlithcleaner.exe\"",
            "pc\\JDOE",
            None
        ));
    }

    #[test]
    fn a_task_pointing_at_another_program_does_not_match() {
        let xml = definition("PC\\jdoe", "C:\\Other\\Thing.exe");
        assert!(!matches_definition(
            &xml,
            "C:\\Program Files\\Norlith Cleaner\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
    }

    #[test]
    fn a_task_for_another_account_does_not_match() {
        let xml = definition("PC\\other", "C:\\Apps\\NorlithCleaner.exe");
        assert!(!matches_definition(
            &xml,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
        // A bare account name from another domain is not accepted either.
        let bare = definition("jdoe", "C:\\Apps\\NorlithCleaner.exe");
        assert!(!matches_definition(
            &bare,
            "C:\\Apps\\NorlithCleaner.exe",
            "OTHERPC\\jdoe",
            None
        ));
    }

    #[test]
    fn a_task_stored_with_an_account_sid_matches() {
        let mut xml = definition("PC\\jdoe", "C:\\Apps\\NorlithCleaner.exe");
        let sid = "S-1-5-21-100-200-300-1001";
        xml = xml.replace("<UserId>PC\\jdoe</UserId>", &format!("<UserId>{sid}</UserId>"));
        assert!(matches_definition(
            &xml,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            Some(sid)
        ));
        assert!(!matches_definition(
            &xml,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            Some("S-1-5-21-999-1001")
        ));
    }

    #[test]
    fn a_disabled_task_or_trigger_does_not_match() {
        let xml = definition("PC\\jdoe", "C:\\Apps\\NorlithCleaner.exe");
        let task_off = xml.replace("<Enabled>true</Enabled>", "<Enabled>false</Enabled>");
        assert!(!matches_definition(
            &task_off,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
        // Only the trigger disabled leaves the task enabled.
        let trigger_off = xml.replacen(
            "<Enabled>true</Enabled>",
            "<Enabled>false</Enabled>",
            1,
        );
        assert!(!matches_definition(
            &trigger_off,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
    }

    #[test]
    fn an_absent_enabled_element_is_read_as_enabled() {
        let xml = "<Task><Principals><Principal><UserId>PC\\jdoe</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals><Triggers><LogonTrigger><UserId>PC\\jdoe</UserId></LogonTrigger></Triggers><Settings></Settings><Actions><Exec><Command>C:\\Apps\\NorlithCleaner.exe</Command></Exec></Actions></Task>";
        assert!(matches_definition(
            xml,
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
    }

    #[test]
    fn a_malformed_definition_does_not_match() {
        assert!(!matches_definition(
            "<Task><broken",
            "C:\\Apps\\NorlithCleaner.exe",
            "PC\\jdoe",
            None
        ));
    }

    #[test]
    fn utf16_files_carry_the_bom_and_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "norlith-test-{}.xml",
            unique_token()
        ));
        let text = "<?xml version=\"1.0\"?>\r\n<Task>caf\u{00e9}</Task>";
        write_utf16_file(&path, text).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), text);
        let _ = fs::remove_file(path);
    }
}
