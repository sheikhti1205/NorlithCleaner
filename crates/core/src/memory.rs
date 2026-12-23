//! One observation of the machine's physical and committed memory, and the labels shown
//! for byte counts.

use std::fmt;
use std::time::SystemTime;

/// One observation of the machine's physical and committed memory. All sizes are bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub total_physical_bytes: u64,
    pub available_physical_bytes: u64,
    pub commit_limit_bytes: u64,
    pub commit_charge_bytes: u64,
    pub captured_at: SystemTime,
}

impl MemorySnapshot {
    /// Physical memory in use, derived as total minus available and never underflowing.
    pub fn used_physical_bytes(&self) -> u64 {
        self.total_physical_bytes
            .saturating_sub(self.available_physical_bytes)
    }
}

/// Raised by a snapshot provider when memory could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySnapshotUnavailable {
    pub native_error_code: i32,
    pub message: String,
}

impl MemorySnapshotUnavailable {
    pub fn new(native_error_code: i32, message: impl Into<String>) -> Self {
        Self {
            native_error_code,
            message: message.into(),
        }
    }
}

impl fmt::Display for MemorySnapshotUnavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for MemorySnapshotUnavailable {}

/// Reads the current memory figures from the operating system.
pub trait MemorySnapshotProvider: Send + Sync {
    /// Takes one fresh observation.
    fn get_snapshot(&self) -> Result<MemorySnapshot, MemorySnapshotUnavailable>;
}

const KILOBYTE: u64 = 1024;
const MEGABYTE: u64 = KILOBYTE * 1024;
const GIGABYTE: u64 = MEGABYTE * 1024;

/// Turns raw byte counts into the short labels shown in the window.
pub struct MemoryDisplay;

impl MemoryDisplay {
    /// Formats a byte count as a short human-readable label, rounding to one decimal.
    pub fn format_bytes(bytes: u64) -> String {
        if bytes < KILOBYTE {
            return format!("{bytes} B");
        }

        if bytes < MEGABYTE {
            return format!("{} KB", one_decimal(bytes as f64 / KILOBYTE as f64));
        }

        if bytes < GIGABYTE {
            return format!("{} MB", one_decimal(bytes as f64 / MEGABYTE as f64));
        }

        format!("{} GB", one_decimal(bytes as f64 / GIGABYTE as f64))
    }

    /// Formats a signed byte change with an explicit leading sign.
    pub fn format_signed_bytes(change: i64) -> String {
        if change >= 0 {
            format!("+{}", Self::format_bytes(change as u64))
        } else {
            format!("-{}", Self::format_bytes(change.unsigned_abs()))
        }
    }

    /// Returns `part` as a percentage of `total`, clamped at 100. Zero total gives zero.
    pub fn percent_of(part: u64, total: u64) -> f64 {
        if total == 0 {
            return 0.0;
        }

        let value = (part as f64 / total as f64) * 100.0;
        if value > 100.0 {
            100.0
        } else {
            value
        }
    }
}

/// Formats a non-negative value with at most one decimal and no trailing `.0`.
fn one_decimal(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    let text = format!("{rounded:.1}");
    let trimmed = text.strip_suffix(".0").unwrap_or(&text);
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(total: u64, available: u64) -> MemorySnapshot {
        MemorySnapshot {
            total_physical_bytes: total,
            available_physical_bytes: available,
            commit_limit_bytes: total * 2,
            commit_charge_bytes: total / 2,
            captured_at: SystemTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn used_physical_bytes_is_total_minus_available() {
        assert_eq!(create(32_000, 12_000).used_physical_bytes(), 20_000);
    }

    #[test]
    fn used_physical_bytes_never_underflows() {
        assert_eq!(create(12_000, 32_000).used_physical_bytes(), 0);
    }

    #[test]
    fn an_idle_machine_reports_zero_used() {
        assert_eq!(create(16_000, 16_000).used_physical_bytes(), 0);
    }

    #[test]
    fn snapshots_with_identical_values_are_equal() {
        assert_eq!(create(32_000, 12_000), create(32_000, 12_000));
    }

    #[test]
    fn format_bytes_uses_the_units_windows_shows() {
        assert_eq!(MemoryDisplay::format_bytes(0), "0 B");
        assert_eq!(MemoryDisplay::format_bytes(1), "1 B");
        assert_eq!(MemoryDisplay::format_bytes(512), "512 B");
        assert_eq!(MemoryDisplay::format_bytes(1023), "1023 B");
        assert_eq!(MemoryDisplay::format_bytes(1024), "1 KB");
        assert_eq!(MemoryDisplay::format_bytes(1536), "1.5 KB");
        assert_eq!(MemoryDisplay::format_bytes(1_048_576), "1 MB");
        assert_eq!(MemoryDisplay::format_bytes(1_073_741_824), "1 GB");
        assert_eq!(MemoryDisplay::format_bytes(17_179_869_184), "16 GB");
    }

    #[test]
    fn format_bytes_rounds_to_one_decimal() {
        let bytes = (31.8 * 1024.0 * 1024.0 * 1024.0) as u64;
        assert_eq!(MemoryDisplay::format_bytes(bytes), "31.8 GB");
    }

    #[test]
    fn format_signed_bytes_uses_the_same_binary_labels_as_format_bytes() {
        assert_eq!(MemoryDisplay::format_signed_bytes(0), "+0 B");
        assert_eq!(
            MemoryDisplay::format_signed_bytes(7 * MEGABYTE as i64),
            "+7 MB"
        );
        assert_eq!(
            MemoryDisplay::format_signed_bytes(-(7 * MEGABYTE as i64)),
            "-7 MB"
        );
        assert_eq!(MemoryDisplay::format_signed_bytes(-1536), "-1.5 KB");
    }

    #[test]
    fn percent_of_returns_a_fraction_of_the_total() {
        assert_eq!(MemoryDisplay::percent_of(8, 32), 25.0);
        assert_eq!(MemoryDisplay::percent_of(16, 32), 50.0);
    }

    #[test]
    fn percent_of_returns_zero_when_there_is_no_total() {
        assert_eq!(MemoryDisplay::percent_of(0, 0), 0.0);
        assert_eq!(MemoryDisplay::percent_of(1234, 0), 0.0);
    }

    #[test]
    fn percent_of_clamps_at_one_hundred() {
        assert_eq!(MemoryDisplay::percent_of(40, 20), 100.0);
    }

    #[test]
    fn percent_of_keeps_fractional_precision() {
        let rounded = (MemoryDisplay::percent_of(1, 3) * 10.0).round() / 10.0;
        assert_eq!(rounded, 33.3);
    }
}
