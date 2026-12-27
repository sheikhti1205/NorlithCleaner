//! Bounded, checksummed machine-wide sample log for the optional pre-sign-in
//! recorder.
//!
//! The log is deliberately plain text with a versioned header so it can be
//! inspected and recovered without a second store. Each batch line carries the
//! boot identity, sequence, timestamps and machine totals only; personal app
//! names never belong here. A torn final line is ignored on read, interior
//! corrupt lines are skipped and counted, and appends are bounded per batch.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Format version written in the log header.
pub const MACHINE_LOG_VERSION: u32 = 1;
/// File name under the machine data folder.
pub const MACHINE_LOG_FILE: &str = "machine-samples.log";
/// Longest batch accepted by one append call.
pub const MAX_BATCH_SAMPLES: usize = 256;

const HEADER: &str = "NORLITH-MACHINE-LOG";

/// One machine-wide sample. App names and user identities never belong here.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineSample {
    pub boot_id: String,
    pub sequence: u64,
    pub at_unix: u64,
    pub uptime_ms: u64,
    pub cpu_percent: Option<f32>,
    pub memory_total_bytes: Option<u64>,
    pub memory_used_bytes: Option<u64>,
    pub disk_read_bytes_per_second: Option<u64>,
    pub disk_write_bytes_per_second: Option<u64>,
    pub network_receive_bytes_per_second: Option<u64>,
    pub network_send_bytes_per_second: Option<u64>,
}

/// Result of reading the machine log.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MachineLogRead {
    pub samples: Vec<MachineSample>,
    pub torn_tail_dropped: bool,
    pub corrupt_lines: usize,
}

/// Resolves the protected machine data folder from a ProgramData value.
pub fn machine_log_dir_from_programdata(program_data: &str) -> Option<PathBuf> {
    let trimmed = program_data.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Path::new(trimmed).join("NorlithCleaner"))
}

/// Appends validated machine samples to `dir/machine-samples.log`.
pub fn append_machine_samples(dir: &Path, samples: &[MachineSample]) -> Result<(), String> {
    if samples.is_empty() {
        return Ok(());
    }
    if samples.len() > MAX_BATCH_SAMPLES {
        return Err(format!(
            "A machine batch may contain at most {MAX_BATCH_SAMPLES} samples."
        ));
    }
    let path = prepare_log(dir)?;
    let mut buffer = String::new();
    for sample in samples {
        validate_sample(sample)?;
        buffer.push_str(&encode_line(sample)?);
        buffer.push('\n');
    }
    let mut file = OpenOptions::new()
        .append(true)
        .open(&path)
        .map_err(|error| format!("The machine log could not be opened: {error}"))?;
    file.write_all(buffer.as_bytes())
        .map_err(|error| format!("The machine log could not be written: {error}"))?;
    file.sync_data()
        .map_err(|error| format!("The machine log could not be flushed: {error}"))
}

/// Reads all valid machine samples from `dir/machine-samples.log`.
pub fn read_machine_samples(dir: &Path) -> Result<MachineLogRead, String> {
    let path = dir.join(MACHINE_LOG_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(MachineLogRead::default())
        }
        Err(error) => return Err(format!("The machine log could not be read: {error}")),
    };
    parse_log(&text)
}

/// Bounded read-only summary shown in Settings for the machine log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineLogSummary {
    pub exists: bool,
    pub sample_count: usize,
    pub boot_count: usize,
    pub oldest_at_unix: Option<u64>,
    pub newest_at_unix: Option<u64>,
    pub size_bytes: u64,
    pub corrupt_lines: usize,
    pub torn_tail_dropped: bool,
}

/// Reads the machine log and summarizes it without exposing sample details.
pub fn summarize_machine_log(dir: &Path) -> Result<MachineLogSummary, String> {
    let path = dir.join(MACHINE_LOG_FILE);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(MachineLogSummary::default())
        }
        Err(error) => return Err(format!("The machine log could not be checked: {error}")),
    };
    let read = read_machine_samples(dir)?;
    let mut boots: Vec<&str> = read
        .samples
        .iter()
        .map(|sample| sample.boot_id.as_str())
        .collect();
    boots.sort_unstable();
    boots.dedup();
    let oldest = read.samples.iter().map(|sample| sample.at_unix).min();
    let newest = read.samples.iter().map(|sample| sample.at_unix).max();
    Ok(MachineLogSummary {
        exists: true,
        sample_count: read.samples.len(),
        boot_count: boots.len(),
        oldest_at_unix: oldest,
        newest_at_unix: newest,
        size_bytes: metadata.len(),
        corrupt_lines: read.corrupt_lines,
        torn_tail_dropped: read.torn_tail_dropped,
    })
}

/// Deletes the machine log file, returning whether a file was removed. The
/// folder itself is left in place; missing files are not an error.
pub fn delete_machine_log(dir: &Path) -> Result<bool, String> {
    match fs::remove_file(dir.join(MACHINE_LOG_FILE)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("The machine log could not be deleted: {error}")),
    }
}

/// Parses the versioned machine log text.
pub fn parse_log(text: &str) -> Result<MachineLogRead, String> {
    let mut lines = text.split('\n');
    let header = lines
        .next()
        .map(|line| line.trim_end_matches('\r'))
        .unwrap_or_default();
    let expected = format!("{HEADER}\t{MACHINE_LOG_VERSION}");
    if header != expected {
        return Err(format!(
            "The machine log header is not the supported format: {}",
            if header.is_empty() { "<empty>" } else { header }
        ));
    }
    let remaining: Vec<&str> = lines.collect();
    let last_index = remaining.iter().rposition(|line| !line.trim().is_empty());
    let mut result = MachineLogRead::default();
    for (index, raw) in remaining.iter().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        match decode_line(line) {
            Ok(sample) => result.samples.push(sample),
            Err(_) => {
                if Some(index) == last_index {
                    result.torn_tail_dropped = true;
                } else {
                    result.corrupt_lines = result.corrupt_lines.saturating_add(1);
                }
            }
        }
    }
    Ok(result)
}

fn prepare_log(dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("The machine data folder could not be created: {error}"))?;
    let path = dir.join(MACHINE_LOG_FILE);
    let header = format!("{HEADER}\t{MACHINE_LOG_VERSION}\n");
    match fs::read_to_string(&path) {
        Ok(existing) => {
            if existing.trim().is_empty() {
                fs::write(&path, &header).map_err(|error| {
                    format!("The machine log header could not be written: {error}")
                })?;
            } else if existing.trim_end_matches(['\r', '\n']) != header.trim_end_matches('\n') {
                return Err(
                    "The existing machine log has an unsupported header; nothing was appended."
                        .to_string(),
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::write(&path, &header)
                .map_err(|error| format!("The machine log could not be created: {error}"))?;
        }
        Err(error) => return Err(format!("The machine log could not be checked: {error}")),
    }
    Ok(path)
}

fn validate_sample(sample: &MachineSample) -> Result<(), String> {
    if sample.boot_id.trim().is_empty()
        || sample.boot_id.chars().any(|c| c.is_control() || c == '\t')
    {
        return Err("A machine sample needs a clean boot identity.".to_string());
    }
    if let Some(cpu) = sample.cpu_percent {
        if !cpu.is_finite() || !(0.0..=100.0).contains(&cpu) {
            return Err("The CPU percentage in a machine sample is invalid.".to_string());
        }
    }
    Ok(())
}

fn encode_line(sample: &MachineSample) -> Result<String, String> {
    let cpu = sample
        .cpu_percent
        .map(|value| format!("{value:.2}"))
        .unwrap_or_else(|| "-".to_string());
    let optional = |value: Option<u64>| {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "-".to_string())
    };
    let body = format!(
        "B\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        sample.boot_id.trim(),
        sample.sequence,
        sample.at_unix,
        sample.uptime_ms,
        cpu,
        optional(sample.memory_total_bytes),
        optional(sample.memory_used_bytes),
        optional(sample.disk_read_bytes_per_second),
        optional(sample.disk_write_bytes_per_second),
        optional(sample.network_receive_bytes_per_second),
        optional(sample.network_send_bytes_per_second),
    );
    let checksum = fnv1a64(body.as_bytes());
    Ok(format!("{body}\t{checksum:016x}"))
}

fn decode_line(line: &str) -> Result<MachineSample, String> {
    let (body, checksum) = line
        .rsplit_once('\t')
        .ok_or_else(|| "The machine log line has no checksum.".to_string())?;
    let expected = fnv1a64(body.as_bytes());
    let parsed = u64::from_str_radix(checksum, 16)
        .map_err(|_| "The machine log checksum is not hexadecimal.".to_string())?;
    if parsed != expected {
        return Err("The machine log checksum does not match.".to_string());
    }
    let fields: Vec<&str> = body.split('\t').collect();
    if fields.len() != 12 || fields[0] != "B" {
        return Err("The machine log batch field count is wrong.".to_string());
    }
    let boot_id = fields[1].to_string();
    if boot_id.is_empty() {
        return Err("The machine log batch has no boot identity.".to_string());
    }
    let sequence = parse_u64(fields[2])?;
    let at_unix = parse_u64(fields[3])?;
    let uptime_ms = parse_u64(fields[4])?;
    let cpu_percent = match fields[5] {
        "-" => None,
        value => {
            let parsed: f32 = value
                .parse()
                .map_err(|_| "The machine log CPU field is invalid.".to_string())?;
            if !parsed.is_finite() || !(0.0..=100.0).contains(&parsed) {
                return Err("The machine log CPU field is out of range.".to_string());
            }
            Some(parsed)
        }
    };
    let sample = MachineSample {
        boot_id,
        sequence,
        at_unix,
        uptime_ms,
        cpu_percent,
        memory_total_bytes: parse_optional_u64(fields[6])?,
        memory_used_bytes: parse_optional_u64(fields[7])?,
        disk_read_bytes_per_second: parse_optional_u64(fields[8])?,
        disk_write_bytes_per_second: parse_optional_u64(fields[9])?,
        network_receive_bytes_per_second: parse_optional_u64(fields[10])?,
        network_send_bytes_per_second: parse_optional_u64(fields[11])?,
    };
    validate_sample(&sample)?;
    Ok(sample)
}

fn parse_u64(value: &str) -> Result<u64, String> {
    value
        .parse()
        .map_err(|_| "A machine log integer field is invalid.".to_string())
}

fn parse_optional_u64(value: &str) -> Result<Option<u64>, String> {
    if value == "-" {
        Ok(None)
    } else {
        parse_u64(value).map(Some)
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "norlith-machine-log-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    fn sample(sequence: u64, cpu: Option<f32>) -> MachineSample {
        MachineSample {
            boot_id: "boot-a".to_string(),
            sequence,
            at_unix: 1_800_000_000 + sequence,
            uptime_ms: 4_000 + sequence * 1_000,
            cpu_percent: cpu,
            memory_total_bytes: Some(16 * 1024 * 1024 * 1024),
            memory_used_bytes: Some(8 * 1024 * 1024 * 1024),
            disk_read_bytes_per_second: None,
            disk_write_bytes_per_second: None,
            network_receive_bytes_per_second: Some(120_000),
            network_send_bytes_per_second: None,
        }
    }

    #[test]
    fn append_and_read_round_trip_preserves_optional_fields() {
        let dir = temp_dir("roundtrip");
        let first = sample(1, Some(12.5));
        let second = sample(2, None);
        append_machine_samples(&dir, &[first.clone(), second.clone()]).unwrap();
        let read = read_machine_samples(&dir).unwrap();
        assert_eq!(read.samples, vec![first, second]);
        assert!(!read.torn_tail_dropped);
        assert_eq!(read.corrupt_lines, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn torn_tail_is_ignored_while_interior_corruption_is_counted() {
        let dir = temp_dir("recovery");
        append_machine_samples(&dir, &[sample(1, Some(10.0))]).unwrap();
        let path = dir.join(MACHINE_LOG_FILE);
        let mut text = fs::read_to_string(&path).unwrap();
        let good_line = encode_line(&sample(2, Some(20.0))).unwrap();
        text.push_str(&good_line.replace("20.00", "99.99"));
        text.push('\n');
        text.push_str(&encode_line(&sample(3, Some(30.0))).unwrap());
        text.push('\n');
        // Simulate a torn write on the final line.
        text.push_str("B\tboot-a\t4\tbroken");
        fs::write(&path, &text).unwrap();
        let read = read_machine_samples(&dir).unwrap();
        assert_eq!(read.samples.len(), 2);
        assert_eq!(read.samples[0].sequence, 1);
        assert_eq!(read.samples[1].sequence, 3);
        assert_eq!(read.corrupt_lines, 1);
        assert!(read.torn_tail_dropped);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn summary_counts_boots_and_delete_is_idempotent() {
        let dir = temp_dir("summary");
        let mut second_boot = sample(3, Some(20.0));
        second_boot.boot_id = "boot-b".to_string();
        append_machine_samples(&dir, &[sample(1, Some(10.0)), second_boot]).unwrap();
        let summary = summarize_machine_log(&dir).unwrap();
        assert!(summary.exists);
        assert_eq!(summary.sample_count, 2);
        assert_eq!(summary.boot_count, 2);
        assert_eq!(summary.oldest_at_unix, Some(1_800_000_001));
        assert_eq!(summary.newest_at_unix, Some(1_800_000_003));
        assert!(summary.size_bytes > 0);
        assert_eq!(summary.corrupt_lines, 0);
        assert!(delete_machine_log(&dir).unwrap());
        assert!(!delete_machine_log(&dir).unwrap());
        let missing = summarize_machine_log(&dir).unwrap();
        assert!(!missing.exists);
        assert_eq!(missing.sample_count, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_header_and_oversized_batch_are_refused() {
        let dir = temp_dir("header");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MACHINE_LOG_FILE), "WRONG\t1\n").unwrap();
        assert!(append_machine_samples(&dir, &[sample(1, None)]).is_err());
        assert!(read_machine_samples(&dir).is_err());
        let samples = vec![sample(1, None); MAX_BATCH_SAMPLES + 1];
        assert!(append_machine_samples(&dir, &samples).is_err());
        assert_eq!(
            parse_log("NORLITH-MACHINE-LOG\t1\n").unwrap().samples.len(),
            0
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_values_are_rejected_and_programdata_path_is_derived() {
        let dir = temp_dir("invalid");
        let mut bad = sample(1, Some(101.0));
        assert!(append_machine_samples(&dir, &[bad.clone()]).is_err());
        bad.cpu_percent = None;
        bad.boot_id = "bad\tboot".to_string();
        assert!(append_machine_samples(&dir, &[bad]).is_err());
        assert_eq!(
            machine_log_dir_from_programdata(r"C:\ProgramData"),
            Some(PathBuf::from(r"C:\ProgramData").join("NorlithCleaner"))
        );
        assert_eq!(machine_log_dir_from_programdata("  "), None);
    }
}
