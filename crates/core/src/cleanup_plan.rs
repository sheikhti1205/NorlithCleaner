//! Preview rows for a cleanup selection and receipts built from a real run.
//!
//! Preview estimates come only from bytes the supplied snapshot can measure and
//! are always labelled `Estimate` or `Unavailable`. A receipt copies only what
//! a `CleanupReport` recorded; it never turns missing outcomes into success.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::memory::MemoryDisplay;
use crate::metrics::Provenance;
use crate::operations::{
    CleanupReport, MemoryOperation, MemoryOperationCatalog, OperationOutcome, OperationRisk,
};

/// Number of operations, used to size the per-operation candidate table.
pub const OPERATION_SLOTS: usize = MemoryOperation::ALL.len();

/// The reason attached whenever a snapshot cannot measure an operation's reclaim.
pub const UNAVAILABLE_RECLAIM_REASON: &str =
    "Reclaim for this operation cannot be measured from the current snapshot.";

/// Preview inputs. Only fields the caller leaves as `Some` count as measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupPreviewSnapshot {
    available_physical_bytes: Option<u64>,
    total_physical_bytes: Option<u64>,
    candidate_bytes: [Option<u64>; OPERATION_SLOTS],
}

impl Default for CleanupPreviewSnapshot {
    fn default() -> Self {
        Self {
            available_physical_bytes: None,
            total_physical_bytes: None,
            candidate_bytes: [None; OPERATION_SLOTS],
        }
    }
}

impl CleanupPreviewSnapshot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_available_physical_bytes(mut self, bytes: u64) -> Self {
        self.available_physical_bytes = Some(bytes);
        self
    }

    pub fn with_total_physical_bytes(mut self, bytes: u64) -> Self {
        self.total_physical_bytes = Some(bytes);
        self
    }

    pub fn with_candidate(mut self, operation: MemoryOperation, bytes: u64) -> Self {
        self.candidate_bytes[operation.order()] = Some(bytes);
        self
    }

    pub fn available_physical_bytes(&self) -> Option<u64> {
        self.available_physical_bytes
    }

    pub fn total_physical_bytes(&self) -> Option<u64> {
        self.total_physical_bytes
    }

    pub fn candidate_bytes_for(&self, operation: MemoryOperation) -> Option<u64> {
        self.candidate_bytes[operation.order()]
    }
}

/// A user-facing word for the risk level.
pub fn risk_label(risk: OperationRisk) -> &'static str {
    match risk {
        OperationRisk::Low => "Low",
        OperationRisk::Moderate => "Moderate",
        OperationRisk::High => "High",
    }
}

/// One preview row for a selected operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupPreviewRow {
    pub operation: MemoryOperation,
    pub id: &'static str,
    pub label: &'static str,
    pub risk: OperationRisk,
    pub risk_label: &'static str,
    pub description: &'static str,
    pub impact: &'static str,
    pub estimated_reclaim_bytes: Option<u64>,
    pub estimate_provenance: Provenance,
    pub estimate_reason: Option<&'static str>,
}

/// Builds preview rows for a selection in execution order, with each operation
/// shown once. Reclaim is estimated only for candidates the snapshot measured.
pub fn preview_rows(
    operations: &[MemoryOperation],
    snapshot: &CleanupPreviewSnapshot,
) -> Vec<CleanupPreviewRow> {
    MemoryOperationCatalog::in_execution_order(operations)
        .into_iter()
        .map(|operation| {
            let info = MemoryOperationCatalog::get_info(operation);
            let measured = snapshot.candidate_bytes_for(operation);
            let (estimated_reclaim_bytes, estimate_provenance, estimate_reason) = match measured {
                Some(bytes) => (Some(bytes), Provenance::Estimate, None),
                None => (
                    None,
                    Provenance::Unavailable,
                    Some(UNAVAILABLE_RECLAIM_REASON),
                ),
            };
            CleanupPreviewRow {
                operation,
                id: operation.name(),
                label: info.display_name,
                risk: info.risk,
                risk_label: risk_label(info.risk),
                description: info.description,
                impact: info.trade_off,
                estimated_reclaim_bytes,
                estimate_provenance,
                estimate_reason,
            }
        })
        .collect()
}

/// One operation as a receipt records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptOperationRow {
    pub operation: MemoryOperation,
    pub display_name: &'static str,
    pub succeeded: bool,
    pub duration: Duration,
    pub native_error_code: i32,
    pub failure_message: Option<String>,
}

/// The record of one actual cleanup run, derived only from a `CleanupReport`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupReceipt {
    pub started_at: SystemTime,
    pub finished_at: SystemTime,
    pub elapsed: Duration,
    pub available_before_bytes: u64,
    pub available_after_bytes: u64,
    pub available_change_bytes: i64,
    pub succeeded_count: usize,
    pub failed_count: usize,
    pub all_succeeded: bool,
    pub rows: Vec<ReceiptOperationRow>,
    pub lines: Vec<String>,
}

impl CleanupReceipt {
    pub fn from_report(report: &CleanupReport) -> Self {
        let rows: Vec<ReceiptOperationRow> = report.outcomes.iter().map(receipt_row).collect();
        let succeeded_count = rows.iter().filter(|row| row.succeeded).count();
        let failed_count = rows.len() - succeeded_count;
        let mut receipt = Self {
            started_at: report.started_at,
            finished_at: report.finished_at,
            elapsed: report.duration(),
            available_before_bytes: report.before.available_physical_bytes,
            available_after_bytes: report.after.available_physical_bytes,
            available_change_bytes: report.available_bytes_change(),
            succeeded_count,
            failed_count,
            // An empty run has no success to claim, even though `all` on an
            // empty outcome list is true.
            all_succeeded: !rows.is_empty() && report.all_succeeded(),
            rows,
            lines: Vec::new(),
        };
        receipt.lines = build_receipt_lines(&receipt);
        receipt
    }

    pub fn to_text(&self) -> String {
        self.lines.join("\n")
    }
}

impl fmt::Display for CleanupReceipt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_text())
    }
}

/// Formats a report's receipt text without keeping the receipt.
pub fn format_receipt(report: &CleanupReport) -> String {
    CleanupReceipt::from_report(report).to_text()
}

fn receipt_row(outcome: &OperationOutcome) -> ReceiptOperationRow {
    ReceiptOperationRow {
        operation: outcome.operation,
        display_name: MemoryOperationCatalog::get_info(outcome.operation).display_name,
        succeeded: outcome.succeeded,
        duration: outcome.duration,
        native_error_code: outcome.native_error_code,
        failure_message: outcome.failure_message.clone(),
    }
}

fn build_receipt_lines(receipt: &CleanupReceipt) -> Vec<String> {
    let total = receipt.succeeded_count + receipt.failed_count;
    let mut lines = vec![
        "Cleanup receipt".to_string(),
        format!("Started: {}", format_utc_timestamp(receipt.started_at)),
        format!("Finished: {}", format_utc_timestamp(receipt.finished_at)),
        format!("Elapsed: {} ms", receipt.elapsed.as_millis()),
        format!(
            "Available memory: {} -> {} ({})",
            MemoryDisplay::format_bytes(receipt.available_before_bytes),
            MemoryDisplay::format_bytes(receipt.available_after_bytes),
            format_byte_change(receipt.available_change_bytes),
        ),
        format!(
            "Result: {} of {} operations succeeded, {} failed.",
            receipt.succeeded_count, total, receipt.failed_count
        ),
    ];
    if receipt.rows.is_empty() {
        lines.push("No operations were recorded.".to_string());
    }
    for row in &receipt.rows {
        lines.push(format_operation_line(row));
    }
    lines
}

fn format_byte_change(change: i64) -> String {
    if change > 0 {
        format!("+{}", MemoryDisplay::format_bytes(change as u64))
    } else if change < 0 {
        format!("-{}", MemoryDisplay::format_bytes(change.unsigned_abs()))
    } else {
        format!("+{}", MemoryDisplay::format_bytes(0))
    }
}

fn format_operation_line(row: &ReceiptOperationRow) -> String {
    let mut line = format!("- {}: ", row.display_name);
    if row.succeeded {
        line.push_str("succeeded");
    } else {
        line.push_str("failed");
        if let Some(message) = row.failure_message.as_deref().map(str::trim) {
            if !message.is_empty() {
                line.push_str(": ");
                line.push_str(message);
            }
        }
        if row.native_error_code != 0 {
            line.push_str(&format!(" (error code {})", row.native_error_code));
        }
    }
    line.push_str(&format!(" in {} ms", row.duration.as_millis()));
    line
}

const SECONDS_PER_DAY: i64 = 86_400;

fn format_utc_timestamp(time: SystemTime) -> String {
    let seconds = unix_seconds(time);
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let second_of_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs().min(i64::MAX as u64) as i64,
        Err(error) => {
            let duration = error.duration();
            let seconds = duration.as_secs().min(i64::MAX as u64) as i64;
            if duration.subsec_nanos() == 0 {
                -seconds
            } else {
                -seconds - 1
            }
        }
    }
}

/// Converts days since 1970-01-01 into a proleptic Gregorian date using the
/// well-known civil-from-days decomposition, so no date library is needed.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    const DAYS_PER_ERA: i64 = 146_097;

    let shifted = days + 719_468;
    let era = shifted.div_euclid(DAYS_PER_ERA);
    let day_of_era = shifted - era * DAYS_PER_ERA;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemorySnapshot;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn memory_snapshot(total: u64, available: u64) -> MemorySnapshot {
        MemorySnapshot {
            total_physical_bytes: total,
            available_physical_bytes: available,
            commit_limit_bytes: total.saturating_mul(2),
            commit_charge_bytes: total / 2,
            captured_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn outcome(
        operation: MemoryOperation,
        succeeded: bool,
        duration_ms: u64,
        code: i32,
        message: Option<&str>,
    ) -> OperationOutcome {
        OperationOutcome {
            operation,
            succeeded,
            duration: Duration::from_millis(duration_ms),
            native_error_code: code,
            failure_message: message.map(|message| message.to_string()),
        }
    }

    #[test]
    fn preview_rows_follow_execution_order_and_catalog_metadata() {
        let selection = [
            MemoryOperation::SystemFileCache,
            MemoryOperation::CombinedPageList,
            MemoryOperation::CombinedPageList,
            MemoryOperation::LowPriorityStandbyList,
        ];
        let rows = preview_rows(&selection, &CleanupPreviewSnapshot::default());

        let operations: Vec<MemoryOperation> = rows.iter().map(|row| row.operation).collect();
        assert_eq!(
            operations,
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::CombinedPageList,
                MemoryOperation::SystemFileCache,
            ]
        );

        for row in &rows {
            let info = MemoryOperationCatalog::get_info(row.operation);
            assert_eq!(row.id, row.operation.name());
            assert_eq!(row.label, info.display_name);
            assert_eq!(row.description, info.description);
            assert_eq!(row.risk, info.risk);
            assert_eq!(row.risk_label, risk_label(info.risk));
            assert_eq!(row.impact, info.trade_off);
            assert_eq!(row.estimated_reclaim_bytes, None);
            assert_eq!(row.estimate_provenance, Provenance::Unavailable);
            assert_eq!(row.estimate_reason, Some(UNAVAILABLE_RECLAIM_REASON));
        }

        assert_eq!(rows[0].label, "Standby list, low priority");
        assert_eq!(rows[0].risk, OperationRisk::Low);
        assert_eq!(rows[0].risk_label, "Low");
        assert_eq!(rows[1].risk, OperationRisk::Low);
        assert_eq!(rows[2].label, "System file cache");
        assert_eq!(rows[2].risk, OperationRisk::High);
        assert_eq!(rows[2].risk_label, "High");
        assert_eq!(risk_label(OperationRisk::Moderate), "Moderate");
    }

    #[test]
    fn preview_rows_estimate_only_measured_candidates() {
        let snapshot = CleanupPreviewSnapshot::default()
            .with_available_physical_bytes(1_000)
            .with_total_physical_bytes(4_000)
            .with_candidate(MemoryOperation::WorkingSets, 512 * 1024 * 1024)
            .with_candidate(MemoryOperation::LowPriorityStandbyList, 0);

        assert_eq!(snapshot.available_physical_bytes(), Some(1_000));
        assert_eq!(snapshot.total_physical_bytes(), Some(4_000));
        assert_eq!(
            snapshot.candidate_bytes_for(MemoryOperation::WorkingSets),
            Some(512 * 1024 * 1024)
        );
        assert_eq!(
            snapshot.candidate_bytes_for(MemoryOperation::StandbyList),
            None
        );

        let selection = [
            MemoryOperation::WorkingSets,
            MemoryOperation::LowPriorityStandbyList,
            MemoryOperation::StandbyList,
        ];
        let rows = preview_rows(&selection, &snapshot);
        assert_eq!(rows.len(), 3);

        let working = rows
            .iter()
            .find(|row| row.operation == MemoryOperation::WorkingSets)
            .unwrap();
        assert_eq!(
            working.estimated_reclaim_bytes,
            Some(512 * 1024 * 1024)
        );
        assert_eq!(working.estimate_provenance, Provenance::Estimate);
        assert_eq!(working.estimate_reason, None);
        assert_eq!(working.label, "Working sets");
        assert_eq!(working.risk_label, "High");

        let low = rows
            .iter()
            .find(|row| row.operation == MemoryOperation::LowPriorityStandbyList)
            .unwrap();
        assert_eq!(low.estimated_reclaim_bytes, Some(0));
        assert_eq!(low.estimate_provenance, Provenance::Estimate);
        assert_eq!(low.estimate_reason, None);

        let standby = rows
            .iter()
            .find(|row| row.operation == MemoryOperation::StandbyList)
            .unwrap();
        assert_eq!(standby.estimated_reclaim_bytes, None);
        assert_eq!(standby.estimate_provenance, Provenance::Unavailable);
        assert_eq!(
            standby.estimate_reason,
            Some(UNAVAILABLE_RECLAIM_REASON)
        );
    }

    #[test]
    fn empty_selection_and_unmeasured_snapshots_do_not_fabricate_reclaim() {
        let snapshot = CleanupPreviewSnapshot::default().with_available_physical_bytes(4_096);
        assert!(preview_rows(&[], &snapshot).is_empty());

        let defaults = CleanupPreviewSnapshot::default();
        assert_eq!(defaults, CleanupPreviewSnapshot::new());
        assert_eq!(defaults.available_physical_bytes(), None);
        assert_eq!(defaults.total_physical_bytes(), None);
        assert_eq!(
            defaults.candidate_bytes_for(MemoryOperation::SystemFileCache),
            None
        );

        let context_only = CleanupPreviewSnapshot::default()
            .with_available_physical_bytes(3 * GIB)
            .with_total_physical_bytes(8 * GIB);
        let rows = preview_rows(&MemoryOperation::ALL, &context_only);
        assert_eq!(rows.len(), MemoryOperation::ALL.len());
        assert!(rows.iter().all(|row| {
            row.estimated_reclaim_bytes.is_none()
                && row.estimate_provenance == Provenance::Unavailable
                && row.estimate_reason == Some(UNAVAILABLE_RECLAIM_REASON)
        }));
    }

    #[test]
    fn receipt_records_partial_failure_and_formats_from_report() {
        let started = SystemTime::UNIX_EPOCH;
        let finished = started + Duration::from_millis(2_500);
        let report = CleanupReport {
            before: memory_snapshot(4 * GIB, GIB),
            after: memory_snapshot(4 * GIB, GIB + GIB / 2),
            outcomes: vec![
                outcome(MemoryOperation::LowPriorityStandbyList, true, 500, 0, None),
                outcome(
                    MemoryOperation::WorkingSets,
                    false,
                    2_000,
                    5,
                    Some("Access is denied."),
                ),
            ],
            started_at: started,
            finished_at: finished,
        };

        let receipt = CleanupReceipt::from_report(&report);
        assert_eq!(receipt.started_at, started);
        assert_eq!(receipt.finished_at, finished);
        assert_eq!(receipt.elapsed, Duration::from_millis(2_500));
        assert_eq!(receipt.available_before_bytes, GIB);
        assert_eq!(receipt.available_after_bytes, GIB + GIB / 2);
        assert_eq!(receipt.available_change_bytes, (GIB / 2) as i64);
        assert_eq!(receipt.succeeded_count, 1);
        assert_eq!(receipt.failed_count, 1);
        assert!(!receipt.all_succeeded);
        assert_eq!(receipt.rows.len(), 2);

        assert_eq!(
            receipt.rows[0].operation,
            MemoryOperation::LowPriorityStandbyList
        );
        assert_eq!(receipt.rows[0].display_name, "Standby list, low priority");
        assert!(receipt.rows[0].succeeded);
        assert_eq!(receipt.rows[0].duration, Duration::from_millis(500));
        assert_eq!(receipt.rows[0].native_error_code, 0);
        assert_eq!(receipt.rows[0].failure_message, None);

        assert_eq!(receipt.rows[1].operation, MemoryOperation::WorkingSets);
        assert_eq!(receipt.rows[1].display_name, "Working sets");
        assert!(!receipt.rows[1].succeeded);
        assert_eq!(receipt.rows[1].duration, Duration::from_millis(2_000));
        assert_eq!(receipt.rows[1].native_error_code, 5);
        assert_eq!(
            receipt.rows[1].failure_message.as_deref(),
            Some("Access is denied.")
        );

        let expected = [
            "Cleanup receipt",
            "Started: 1970-01-01 00:00:00 UTC",
            "Finished: 1970-01-01 00:00:02 UTC",
            "Elapsed: 2500 ms",
            "Available memory: 1 GB -> 1.5 GB (+512 MB)",
            "Result: 1 of 2 operations succeeded, 1 failed.",
            "- Standby list, low priority: succeeded in 500 ms",
            "- Working sets: failed: Access is denied. (error code 5) in 2000 ms",
        ];
        assert_eq!(receipt.lines.len(), expected.len());
        for (actual, expected_line) in receipt.lines.iter().zip(expected.iter()) {
            assert_eq!(actual.as_str(), *expected_line);
        }
        assert_eq!(receipt.to_text(), expected.join("\n"));
        assert_eq!(format_receipt(&report), expected.join("\n"));
        assert_eq!(receipt.to_string(), expected.join("\n"));
    }

    #[test]
    fn receipt_all_success_records_a_memory_drop() {
        let started = SystemTime::UNIX_EPOCH + Duration::from_secs(3_600);
        let finished = started + Duration::from_millis(750);
        let report = CleanupReport {
            before: memory_snapshot(4 * GIB, 2 * GIB),
            after: memory_snapshot(4 * GIB, 2 * GIB - GIB / 2),
            outcomes: vec![
                outcome(MemoryOperation::ModifiedPageList, true, 400, 0, None),
                outcome(MemoryOperation::CombinedPageList, true, 350, 0, None),
            ],
            started_at: started,
            finished_at: finished,
        };

        let receipt = CleanupReceipt::from_report(&report);
        assert_eq!(receipt.succeeded_count, 2);
        assert_eq!(receipt.failed_count, 0);
        assert!(receipt.all_succeeded);
        assert_eq!(receipt.available_change_bytes, -((GIB / 2) as i64));

        let text = receipt.to_text();
        assert!(text.contains("Started: 1970-01-01 01:00:00 UTC"));
        assert!(text.contains("Finished: 1970-01-01 01:00:00 UTC"));
        assert!(text.contains("Elapsed: 750 ms"));
        assert!(text.contains("Available memory: 2 GB -> 1.5 GB (-512 MB)"));
        assert!(text.contains("Result: 2 of 2 operations succeeded, 0 failed."));
        assert!(text.contains("- Modified page list: succeeded in 400 ms"));
        assert!(text.contains("- Combined page list: succeeded in 350 ms"));
        assert!(!text.contains("No operations were recorded."));
    }

    #[test]
    fn receipt_empty_outcomes_does_not_claim_success() {
        let instant = SystemTime::UNIX_EPOCH;
        let report = CleanupReport {
            before: memory_snapshot(2 * GIB, GIB),
            after: memory_snapshot(2 * GIB, GIB),
            outcomes: Vec::new(),
            started_at: instant,
            finished_at: instant,
        };
        assert!(report.all_succeeded());
        let receipt = CleanupReceipt::from_report(&report);

        assert!(receipt.rows.is_empty());
        assert_eq!(receipt.succeeded_count, 0);
        assert_eq!(receipt.failed_count, 0);
        assert!(!receipt.all_succeeded);
        assert_eq!(receipt.available_change_bytes, 0);

        let text = receipt.to_text();
        assert!(text.contains("Elapsed: 0 ms"));
        assert!(text.contains("Available memory: 1 GB -> 1 GB (+0 B)"));
        assert!(text.contains("Result: 0 of 0 operations succeeded, 0 failed."));
        assert!(text.contains("No operations were recorded."));
        assert!(!text.contains("- "));
    }

    #[test]
    fn receipt_operation_lines_show_only_recorded_errors() {
        let instant = SystemTime::UNIX_EPOCH;
        let report = CleanupReport {
            before: memory_snapshot(2 * GIB, GIB),
            after: memory_snapshot(2 * GIB, GIB),
            outcomes: vec![
                outcome(MemoryOperation::StandbyList, false, 10, 0, Some("   ")),
                outcome(MemoryOperation::RegistryCache, false, 20, 5, None),
                outcome(
                    MemoryOperation::SystemFileCache,
                    false,
                    30,
                    87,
                    Some("The parameter is incorrect."),
                ),
            ],
            started_at: instant,
            finished_at: instant,
        };

        let receipt = CleanupReceipt::from_report(&report);
        assert_eq!(receipt.succeeded_count, 0);
        assert_eq!(receipt.failed_count, 3);
        assert!(!receipt.all_succeeded);

        let expected_rows = [
            "- Standby list, all: failed in 10 ms",
            "- Registry cache: failed (error code 5) in 20 ms",
            "- System file cache: failed: The parameter is incorrect. (error code 87) in 30 ms",
        ];
        assert_eq!(receipt.lines.len(), 6 + expected_rows.len());
        for (actual, expected) in receipt.lines.iter().skip(6).zip(expected_rows) {
            assert_eq!(actual.as_str(), expected);
        }
        assert!(receipt
            .to_text()
            .contains("Result: 0 of 3 operations succeeded, 3 failed."));
        assert!(!receipt
            .lines
            .iter()
            .any(|line| line.contains("succeeded in")));
    }

    #[test]
    fn receipt_keeps_report_times_without_inventing_elapsed_time() {
        let started = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let finished = SystemTime::UNIX_EPOCH + Duration::from_secs(5);
        let report = CleanupReport {
            before: memory_snapshot(2 * GIB, GIB),
            after: memory_snapshot(2 * GIB, GIB),
            outcomes: vec![outcome(
                MemoryOperation::LowPriorityStandbyList,
                true,
                0,
                0,
                None,
            )],
            started_at: started,
            finished_at: finished,
        };

        let receipt = CleanupReceipt::from_report(&report);
        assert_eq!(receipt.started_at, started);
        assert_eq!(receipt.finished_at, finished);
        assert_eq!(receipt.elapsed, Duration::ZERO);
        assert!(receipt.all_succeeded);
        let text = receipt.to_text();
        assert!(text.contains("Started: 1970-01-01 00:00:10 UTC"));
        assert!(text.contains("Finished: 1970-01-01 00:00:05 UTC"));
        assert!(text.contains("Elapsed: 0 ms"));
        assert!(text.contains("- Standby list, low priority: succeeded in 0 ms"));
    }

    #[test]
    fn utc_timestamps_cover_epoch_later_dates_and_before_epoch() {
        let epoch = SystemTime::UNIX_EPOCH;
        assert_eq!(format_utc_timestamp(epoch), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_utc_timestamp(epoch + Duration::from_secs(3_600)),
            "1970-01-01 01:00:00 UTC"
        );
        assert_eq!(
            format_utc_timestamp(epoch + Duration::from_secs(86_400)),
            "1970-01-02 00:00:00 UTC"
        );
        assert_eq!(
            format_utc_timestamp(epoch + Duration::from_secs(1_709_164_800)),
            "2024-02-29 00:00:00 UTC"
        );
        assert_eq!(
            format_utc_timestamp(epoch + Duration::from_secs(1_797_597_296)),
            "2026-12-18 12:34:56 UTC"
        );
        assert_eq!(
            format_utc_timestamp(epoch - Duration::from_secs(1)),
            "1969-12-31 23:59:59 UTC"
        );
        assert_eq!(
            format_utc_timestamp(epoch - Duration::from_millis(500)),
            "1969-12-31 23:59:59 UTC"
        );
    }
}
