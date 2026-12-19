//! App-side health alert bridge: turns a telemetry bundle and the stored health-alert
//! settings into typed alert status, deduplicated tray notification requests and a
//! quiet-mode gate, and carries notifications to Windows through a testable seam.
//!
//! Only fresh live telemetry can alert. Preview, estimate, history, unavailable and
//! stale readings map to `None` in the alert input; `core::alerts` resolves any active
//! alert when its input becomes `None`, so an old or preview value never keeps an alert
//! on screen and never raises one.
//!
//! Low-disk alerts watch the fullest fixed drive: the lowest free percentage among
//! drives Windows reports as fixed whose total and free capacity are both live and
//! available right now. Removable, network, optical and unknown drives are ignored so a
//! full memory card or an unreachable share cannot raise a disk alert.

#![allow(dead_code)]

use std::mem::size_of;

use norlith_core::alerts::{AlertConfig, AlertInput, AlertState};
pub use norlith_core::alerts::{
    AlertEvent, AlertKind, AlertSeverity, AlertTransition, QuietWindow,
};
use norlith_core::metrics::{MetricUnit, Provenance};
use norlith_core::settings::HealthAlertSettings;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_INFO, NIIF_ERROR, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW,
};

use crate::sampler::telemetry::{DriveKind, DriveReading, MetricEntry, TelemetryBundle};

fn kind_index(kind: AlertKind) -> usize {
    match kind {
        AlertKind::MemoryPressure => 0,
        AlertKind::LowDisk => 1,
        AlertKind::BatteryLow => 2,
        AlertKind::BatteryHealth => 3,
    }
}

/// Extracts the live-only alert input from a telemetry bundle.
///
/// A stale bundle yields an empty input. A reading is used only when its entry is
/// fresh `Live` provenance, available, finite and in the expected unit.
pub fn extract_alert_input(bundle: &TelemetryBundle) -> AlertInput {
    if bundle.stale {
        return AlertInput::default();
    }
    AlertInput {
        memory_used_percent: live_percent(&bundle.memory.utilization),
        disk_free_percent: disk_free_percent_from_drives(&bundle.storage.drives),
        battery_percent: live_percent(&bundle.battery.percent),
        battery_health_percent: live_percent(&bundle.battery.health),
    }
}

fn live_percent(entry: &MetricEntry) -> Option<f32> {
    if entry.stale
        || entry.value.provenance != Provenance::Live
        || !entry.is_available()
        || entry.value.unit != MetricUnit::Percent
    {
        return None;
    }
    let value = entry.value.value as f32;
    value.is_finite().then_some(value)
}

fn live_bytes(entry: &MetricEntry) -> Option<f64> {
    if entry.stale
        || entry.value.provenance != Provenance::Live
        || !entry.is_available()
        || entry.value.unit != MetricUnit::Bytes
    {
        return None;
    }
    let value = entry.value.value;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value)
}

/// The lowest free percentage among fixed drives whose total and free capacity are
/// live and available. Returns `None` when no fixed drive has usable capacity.
pub fn disk_free_percent_from_drives(drives: &[DriveReading]) -> Option<f32> {
    let mut worst: Option<f64> = None;
    for drive in drives {
        if drive.kind != DriveKind::Fixed {
            continue;
        }
        let Some(total) = live_bytes(&drive.total) else {
            continue;
        };
        let Some(free) = live_bytes(&drive.free) else {
            continue;
        };
        if total <= 0.0 {
            continue;
        }
        let percent = (free / total * 100.0).clamp(0.0, 100.0);
        if !percent.is_finite() {
            continue;
        }
        worst = Some(match worst {
            Some(current) => current.min(percent),
            None => percent,
        });
    }
    worst.map(|value| value as f32)
}

/// Manual and daily-window quiet state at one local minute of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuietState {
    pub manual: bool,
    pub window_active: bool,
    pub active: bool,
}

impl QuietState {
    /// Whether the rail suppression gate should hold quiet at this state.
    pub fn quiet_for_rail(self) -> bool {
        self.active
    }
}

/// The shared quiet gate: manual quiet mode or the daily quiet window.
///
/// Uses `HealthAlertSettings::is_quiet_at`, the same predicate the alert evaluator
/// derives through `AlertConfig::is_quiet_at`.
pub fn quiet_state(settings: &HealthAlertSettings, local_minute_of_day: u16) -> QuietState {
    let manual = settings.quiet_mode_manual;
    let window_active = settings
        .quiet_window
        .is_some_and(|window| window.contains(local_minute_of_day));
    let active = settings.is_quiet_at(local_minute_of_day);
    QuietState {
        manual,
        window_active,
        active,
    }
}

/// Quiet-mode gate shared with the rail suppression behavior.
pub fn quiet_for_rail(settings: &HealthAlertSettings, local_minute_of_day: u16) -> bool {
    quiet_state(settings, local_minute_of_day).active
}

/// Local minute of day (0..1440) from the Windows local clock.
pub fn local_minute_of_day() -> u16 {
    let local = unsafe { GetLocalTime() };
    minute_of_day(local.wHour, local.wMinute)
}

/// Pure minute-of-day conversion from clock fields, with the hour wrapping and the
/// minute clamped so out-of-range injected values stay inside one day.
pub fn minute_of_day(hour: u16, minute: u16) -> u16 {
    let hour = hour % 24;
    let minute = minute.min(59);
    hour * 60 + minute
}

/// One active alert with the live value and threshold that currently hold it active.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveAlert {
    pub kind: AlertKind,
    pub name: &'static str,
    pub severity: AlertSeverity,
    pub value: f32,
    pub threshold: f32,
    pub message: String,
    pub acknowledged: bool,
}

/// Compact alert status for Overview and Settings cards.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertStatus {
    pub enabled: bool,
    pub quiet: QuietState,
    pub active: Vec<ActiveAlert>,
}

impl Default for AlertStatus {
    fn default() -> Self {
        Self {
            enabled: HealthAlertSettings::default_settings().enabled,
            quiet: QuietState::default(),
            active: Vec::new(),
        }
    }
}

/// Whether a notification request shows a new balloon or clears the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationRequestKind {
    Show,
    Clear,
}

/// A pure notification request, independent of the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRequest {
    pub kind: NotificationRequestKind,
    pub alert: AlertKind,
    pub title: String,
    pub body: String,
}

impl NotificationRequest {
    pub fn show(alert: &ActiveAlert) -> Self {
        Self {
            kind: NotificationRequestKind::Show,
            alert: alert.kind,
            title: alert.name.to_string(),
            body: alert.message.clone(),
        }
    }

    pub fn clear(kind: AlertKind) -> Self {
        Self {
            kind: NotificationRequestKind::Clear,
            alert: kind,
            title: kind.name().to_string(),
            body: String::new(),
        }
    }
}

/// Builds notification requests from one evaluation's events and active alerts.
///
/// A raised event asks for a balloon only when it carries `notify` (quiet mode and
/// cooldown clear it) and tray notifications are enabled. A resolved event always
/// asks to clear the balloon so a notification does not outlive its alert.
pub fn build_notification_requests(
    events: &[AlertEvent],
    active: &[ActiveAlert],
    tray_notifications: bool,
) -> Vec<NotificationRequest> {
    let mut requests = Vec::new();
    for event in events {
        match event.transition {
            AlertTransition::Raised => {
                if !tray_notifications || !event.notify {
                    continue;
                }
                match active.iter().find(|alert| alert.kind == event.kind) {
                    Some(alert) => requests.push(NotificationRequest::show(alert)),
                    None => requests.push(NotificationRequest {
                        kind: NotificationRequestKind::Show,
                        alert: event.kind,
                        title: event.kind.name().to_string(),
                        body: format!("{} is active.", event.kind.name()),
                    }),
                }
            }
            AlertTransition::Resolved => {
                requests.push(NotificationRequest::clear(event.kind));
            }
        }
    }
    requests
}

/// The complete result of one alert evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertOutput {
    pub status: AlertStatus,
    pub events: Vec<AlertEvent>,
    pub notifications: Vec<NotificationRequest>,
}

impl AlertOutput {
    pub fn active(&self) -> &[ActiveAlert] {
        &self.status.active
    }

    pub fn quiet(&self) -> QuietState {
        self.status.quiet
    }

    pub fn quiet_for_rail(&self) -> bool {
        self.status.quiet.quiet_for_rail()
    }

    pub fn has_active(&self) -> bool {
        !self.status.active.is_empty()
    }
}

fn input_value(kind: AlertKind, input: &AlertInput) -> Option<f32> {
    let value = match kind {
        AlertKind::MemoryPressure => input.memory_used_percent,
        AlertKind::LowDisk => input.disk_free_percent,
        AlertKind::BatteryLow => input.battery_percent,
        AlertKind::BatteryHealth => input.battery_health_percent,
    };
    value.filter(|value| value.is_finite())
}

fn threshold_for(kind: AlertKind, config: &AlertConfig) -> f32 {
    match kind {
        AlertKind::MemoryPressure => config.memory_used_threshold_percent,
        AlertKind::LowDisk => config.disk_free_threshold_percent,
        AlertKind::BatteryLow => config.battery_low_threshold_percent,
        AlertKind::BatteryHealth => config.battery_health_threshold_percent,
    }
}

fn alert_message(kind: AlertKind, value: f32, threshold: f32) -> String {
    match kind {
        AlertKind::MemoryPressure => {
            format!("Memory is {value:.0}% in use (threshold {threshold:.0}%).")
        }
        AlertKind::LowDisk => {
            format!("The fullest fixed drive has {value:.0}% free (threshold {threshold:.0}%).")
        }
        AlertKind::BatteryLow => {
            format!("Battery is at {value:.0}% (threshold {threshold:.0}%).")
        }
        AlertKind::BatteryHealth => {
            format!("Battery health is {value:.0}% (threshold {threshold:.0}%).")
        }
    }
}

fn active_alert(
    kind: AlertKind,
    input: &AlertInput,
    config: &AlertConfig,
    acknowledged: bool,
) -> Option<ActiveAlert> {
    let value = input_value(kind, input)?;
    let threshold = threshold_for(kind, config);
    Some(ActiveAlert {
        kind,
        name: kind.name(),
        severity: kind.severity(),
        value,
        threshold,
        message: alert_message(kind, value, threshold),
        acknowledged,
    })
}

/// Stateful alert cache: core evaluation state, per-alert acknowledgement and the last
/// status. It keeps everything in memory and never writes a file.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertBridge {
    state: AlertState,
    acknowledged: [bool; 4],
    status: AlertStatus,
}

impl Default for AlertBridge {
    fn default() -> Self {
        Self {
            state: AlertState::new(),
            acknowledged: [false; 4],
            status: AlertStatus::default(),
        }
    }
}

impl AlertBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates live alert input against the stored health-alert settings at the
    /// supplied clock and local minute of day.
    pub fn evaluate(
        &mut self,
        settings: &HealthAlertSettings,
        input: &AlertInput,
        now_ms: u64,
        local_minute_of_day: u16,
    ) -> AlertOutput {
        let config = settings.alert_config();
        let minute = local_minute_of_day % QuietWindow::MINUTES_PER_DAY;
        let quiet = quiet_state(settings, local_minute_of_day);

        let events = if settings.enabled {
            self.state.evaluate(&config, input, now_ms, minute).events
        } else {
            // An empty input resolves anything still active without raising anything.
            self.state
                .evaluate(&config, &AlertInput::default(), now_ms, minute)
                .events
        };

        for event in &events {
            self.acknowledged[kind_index(event.kind)] = false;
        }

        let active: Vec<ActiveAlert> = if settings.enabled {
            self.state
                .active()
                .into_iter()
                .filter_map(|kind| {
                    let index = kind_index(kind);
                    active_alert(kind, input, &config, self.acknowledged[index])
                })
                .collect()
        } else {
            Vec::new()
        };

        let notifications =
            build_notification_requests(&events, &active, settings.tray_notifications);
        self.status = AlertStatus {
            enabled: settings.enabled,
            quiet,
            active,
        };

        AlertOutput {
            status: self.status.clone(),
            events,
            notifications,
        }
    }

    /// Evaluates the live-only input extracted from a telemetry bundle.
    pub fn evaluate_bundle(
        &mut self,
        settings: &HealthAlertSettings,
        bundle: &TelemetryBundle,
        now_ms: u64,
        local_minute_of_day: u16,
    ) -> AlertOutput {
        let input = extract_alert_input(bundle);
        self.evaluate(settings, &input, now_ms, local_minute_of_day)
    }

    /// The status from the last evaluation, updated by acknowledge and reset.
    pub fn status(&self) -> &AlertStatus {
        &self.status
    }

    /// Active alert kinds in the core evaluation order.
    pub fn active_kinds(&self) -> Vec<AlertKind> {
        self.state.active()
    }

    pub fn is_acknowledged(&self, kind: AlertKind) -> bool {
        self.acknowledged[kind_index(kind)]
    }

    /// Acknowledges one active alert and returns the request that clears its tray
    /// notification. Returns `None` when the alert is not active or already acknowledged.
    pub fn acknowledge(&mut self, kind: AlertKind) -> Option<NotificationRequest> {
        let index = kind_index(kind);
        if !self.state.is_active(kind) || self.acknowledged[index] {
            return None;
        }
        self.acknowledged[index] = true;
        for alert in &mut self.status.active {
            if alert.kind == kind {
                alert.acknowledged = true;
            }
        }
        Some(NotificationRequest::clear(kind))
    }

    /// Acknowledges every active alert that has not been acknowledged yet.
    pub fn acknowledge_all(&mut self) -> Vec<NotificationRequest> {
        self.state
            .active()
            .into_iter()
            .filter_map(|kind| self.acknowledge(kind))
            .collect()
    }

    /// Clears active alerts, acknowledgements and cooldown state, returning clear
    /// requests for anything that was active.
    pub fn reset(&mut self) -> Vec<NotificationRequest> {
        let cleared: Vec<NotificationRequest> = self
            .state
            .active()
            .into_iter()
            .map(NotificationRequest::clear)
            .collect();
        self.state = AlertState::new();
        self.acknowledged = [false; 4];
        self.status.active.clear();
        cleared
    }

    /// Quiet-mode gate for the rail, sharing the evaluator's predicate.
    pub fn quiet_for_rail(&self, settings: &HealthAlertSettings, local_minute_of_day: u16) -> bool {
        quiet_for_rail(settings, local_minute_of_day)
    }
}

/// Sends notification requests somewhere. The OS call lives only in
/// `TrayBalloonNotifier`; tests pass a recording struct or closure.
pub trait TrayNotifier {
    /// Shows or clears the balloon; returns whether the receiver accepted it.
    fn send(&mut self, request: &NotificationRequest) -> bool;
}

impl<F: FnMut(&NotificationRequest) -> bool> TrayNotifier for F {
    fn send(&mut self, request: &NotificationRequest) -> bool {
        self(request)
    }
}

/// Sends requests to the tray icon's balloon through `Shell_NotifyIconW`.
pub struct TrayBalloonNotifier {
    hwnd: HWND,
    u_id: u32,
}

impl TrayBalloonNotifier {
    pub fn new(hwnd: HWND, u_id: u32) -> Self {
        Self { hwnd, u_id }
    }

    /// Uses the icon id `tray.rs` assigns: the current process id.
    pub fn for_process(hwnd: HWND) -> Self {
        let u_id = unsafe { GetCurrentProcessId() };
        Self { hwnd, u_id }
    }
}

impl TrayNotifier for TrayBalloonNotifier {
    fn send(&mut self, request: &NotificationRequest) -> bool {
        shell_notify_balloon(self.hwnd, self.u_id, request)
    }
}

/// Delivers each request through the notifier seam and returns how many were accepted.
pub fn deliver_notifications(
    notifier: &mut dyn TrayNotifier,
    requests: &[NotificationRequest],
) -> usize {
    let mut delivered = 0;
    for request in requests {
        if notifier.send(request) {
            delivered += 1;
        }
    }
    delivered
}

fn copy_utf16(target: &mut [u16], text: &str) {
    target.fill(0);
    if target.is_empty() {
        return;
    }
    for (index, unit) in text.encode_utf16().take(target.len() - 1).enumerate() {
        target[index] = unit;
    }
}

/// Isolated Win32 call: shows a balloon with `NIM_MODIFY` and `NIF_INFO`, or clears it
/// when the request body is empty for a `Clear` request.
pub fn shell_notify_balloon(hwnd: HWND, u_id: u32, request: &NotificationRequest) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = u_id;
    data.uFlags = NIF_INFO;
    match request.kind {
        NotificationRequestKind::Show => {
            copy_utf16(&mut data.szInfoTitle, &request.title);
            copy_utf16(&mut data.szInfo, &request.body);
            data.dwInfoFlags = match request.alert.severity() {
                AlertSeverity::Critical => NIIF_ERROR,
                AlertSeverity::Warning => NIIF_WARNING,
            };
        }
        NotificationRequestKind::Clear => {
            data.szInfo[0] = 0;
            data.szInfoTitle[0] = 0;
            data.dwInfoFlags = NIIF_INFO;
        }
    }
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::telemetry::{
        DriveSample, MachineSnapshot, MemorySnapshot, StorageSnapshot, TelemetryCollector,
    };
    use norlith_core::metrics::{MetricId, MetricValue};
    use norlith_platform::power::PowerSnapshot;

    fn entry_unit(
        id: MetricId,
        value: f64,
        unit: MetricUnit,
        provenance: Provenance,
        stale: bool,
    ) -> MetricEntry {
        MetricEntry {
            value: MetricValue::new(id, value, unit, provenance),
            captured_at: 100,
            stale,
            error: None,
        }
    }

    fn entry(id: MetricId, value: f64, provenance: Provenance, stale: bool) -> MetricEntry {
        entry_unit(id, value, MetricUnit::Percent, provenance, stale)
    }

    fn drive(letter: &str, kind: DriveKind, total: u64, free: u64) -> DriveSample {
        DriveSample {
            letter: letter.to_string(),
            kind,
            total_bytes: Some(total),
            free_bytes: Some(free),
            used_bytes: Some(total.saturating_sub(free)),
            error: None,
        }
    }

    fn battery(percent: Option<f64>, full: Option<f64>, design: Option<f64>) -> PowerSnapshot {
        PowerSnapshot {
            ac_online: Some(false),
            battery_present: Some(true),
            charging: Some(false),
            percent,
            rate_watts: Some(10.0),
            remaining_seconds: Some(3600.0),
            full_charge_capacity_mwh: full,
            design_capacity_mwh: design,
            cycle_count: None,
            error: None,
        }
    }

    fn snapshot(
        captured_at: i64,
        memory_used: Option<u64>,
        memory_total: Option<u64>,
        drives: Vec<DriveSample>,
        power: PowerSnapshot,
    ) -> MachineSnapshot {
        let available = match (memory_total, memory_used) {
            (Some(total), Some(used)) => Some(total.saturating_sub(used)),
            _ => None,
        };
        MachineSnapshot {
            captured_at_unix: captured_at,
            memory: MemorySnapshot {
                total_bytes: memory_total,
                used_bytes: memory_used,
                available_bytes: available,
                ..Default::default()
            },
            storage: StorageSnapshot {
                drives: Some(drives),
                ..Default::default()
            },
            power,
            ..Default::default()
        }
    }

    fn live_snapshot() -> MachineSnapshot {
        snapshot(
            100,
            Some(900),
            Some(1000),
            vec![
                drive("C:", DriveKind::Fixed, 1000, 50),
                drive("D:", DriveKind::Fixed, 1000, 400),
            ],
            battery(Some(10.0), Some(70_000.0), Some(100_000.0)),
        )
    }

    fn live_bundle() -> TelemetryBundle {
        TelemetryCollector::new().update(live_snapshot(), 100)
    }

    fn settings() -> HealthAlertSettings {
        let mut settings = HealthAlertSettings::default_settings();
        settings.tray_notifications = true;
        settings
    }

    #[test]
    fn live_telemetry_values_feed_alerts_and_describe_each_active_alert() {
        let bundle = live_bundle();
        let input = extract_alert_input(&bundle);
        assert_eq!(input.memory_used_percent, Some(90.0));
        assert_eq!(input.disk_free_percent, Some(5.0));
        assert_eq!(input.battery_percent, Some(10.0));
        assert_eq!(input.battery_health_percent, Some(70.0));

        let mut bridge = AlertBridge::new();
        let output = bridge.evaluate_bundle(&settings(), &bundle, 0, 12 * 60);
        assert!(output.status.enabled);
        assert!(!output.status.quiet.active);
        assert!(!output.quiet_for_rail());

        let kinds: Vec<AlertKind> = output.status.active.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, AlertKind::ALL.to_vec());
        let memory = &output.status.active[0];
        assert_eq!(memory.name, "Memory pressure");
        assert_eq!(memory.severity, AlertSeverity::Critical);
        assert_eq!(memory.value, 90.0);
        assert_eq!(memory.threshold, 85.0);
        assert!(memory.message.contains("90%"));
        assert!(!memory.acknowledged);
        let disk = &output.status.active[1];
        assert_eq!(disk.name, "Low disk space");
        assert_eq!(disk.value, 5.0);
        assert_eq!(disk.threshold, 10.0);
        assert_eq!(output.status.active[2].name, "Battery low");
        assert_eq!(output.status.active[3].name, "Battery health");
        assert_eq!(output.status.active[3].severity, AlertSeverity::Warning);

        assert_eq!(output.events.len(), 4);
        assert!(output
            .events
            .iter()
            .all(|event| event.transition == AlertTransition::Raised && event.notify));
        assert_eq!(output.notifications.len(), 4);
        assert!(output
            .notifications
            .iter()
            .all(|request| request.kind == NotificationRequestKind::Show));
        assert_eq!(output.notifications[0].alert, AlertKind::MemoryPressure);
        assert_eq!(output.notifications[0].title, "Memory pressure");
        assert_eq!(output.notifications[0].body, memory.message);
    }

    #[test]
    fn only_fresh_live_finite_percent_entries_are_used() {
        let live = entry(
            MetricId("memory.utilization"),
            91.0,
            Provenance::Live,
            false,
        );
        assert_eq!(live_percent(&live), Some(91.0));

        let stale = entry(MetricId("memory.utilization"), 91.0, Provenance::Live, true);
        assert_eq!(live_percent(&stale), None);
        for provenance in [
            Provenance::Preview,
            Provenance::Estimate,
            Provenance::History,
            Provenance::Unavailable,
        ] {
            let skipped = entry(MetricId("memory.utilization"), 99.0, provenance, false);
            assert_eq!(live_percent(&skipped), None, "{provenance}");
        }
        let nan = entry(
            MetricId("memory.utilization"),
            f64::NAN,
            Provenance::Live,
            false,
        );
        assert_eq!(live_percent(&nan), None);
        let infinite = entry(
            MetricId("memory.utilization"),
            f64::INFINITY,
            Provenance::Live,
            false,
        );
        assert_eq!(live_percent(&infinite), None);
        let wrong_unit = entry_unit(
            MetricId("memory.used"),
            91.0,
            MetricUnit::Bytes,
            Provenance::Live,
            false,
        );
        assert_eq!(live_percent(&wrong_unit), None);
    }

    #[test]
    fn preview_and_unavailable_bundles_never_raise_alerts() {
        let mut bundle = live_bundle();
        bundle.memory.utilization = entry(
            MetricId("memory.utilization"),
            99.0,
            Provenance::Preview,
            false,
        );
        bundle.battery.percent =
            entry(MetricId("battery.percent"), 1.0, Provenance::Preview, false);
        bundle.battery.health = entry(
            MetricId("battery.health"),
            10.0,
            Provenance::Unavailable,
            false,
        );
        for drive in &mut bundle.storage.drives {
            drive.total = entry_unit(
                MetricId("disk.drive.total"),
                1000.0,
                MetricUnit::Bytes,
                Provenance::Live,
                false,
            );
            drive.free = entry_unit(
                MetricId("disk.drive.free"),
                0.0,
                MetricUnit::Bytes,
                Provenance::Preview,
                false,
            );
        }

        let input = extract_alert_input(&bundle);
        assert_eq!(input, AlertInput::default());
        let mut bridge = AlertBridge::new();
        let output = bridge.evaluate_bundle(&settings(), &bundle, 0, 12 * 60);
        assert!(output.status.active.is_empty());
        assert!(output.events.is_empty());
        assert!(output.notifications.is_empty());

        // Non-finite live input from a bad source never raises either.
        let non_finite = AlertInput {
            memory_used_percent: Some(f32::NAN),
            disk_free_percent: Some(f32::INFINITY),
            battery_percent: Some(f32::NEG_INFINITY),
            battery_health_percent: Some(f32::NAN),
        };
        let output = bridge.evaluate(&settings(), &non_finite, 100, 12 * 60);
        assert!(output.status.active.is_empty());
        assert!(output.events.is_empty());
        assert!(output.notifications.is_empty());

        // A live low-disk value still alerts while the other sources stay preview.
        if let Some(drive) = bundle.storage.drives.first_mut() {
            drive.free = entry_unit(
                MetricId("disk.drive.free"),
                50.0,
                MetricUnit::Bytes,
                Provenance::Live,
                false,
            );
        }
        let mixed = extract_alert_input(&bundle);
        assert_eq!(mixed.memory_used_percent, None);
        assert_eq!(mixed.disk_free_percent, Some(5.0));
        assert_eq!(mixed.battery_percent, None);
        assert_eq!(mixed.battery_health_percent, None);
        let mut bridge = AlertBridge::new();
        let output = bridge.evaluate_bundle(&settings(), &bundle, 200, 12 * 60);
        let kinds: Vec<AlertKind> = output.status.active.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, vec![AlertKind::LowDisk]);
        assert_eq!(output.notifications.len(), 1);
    }

    #[test]
    fn stale_bundle_never_raises_and_resolves_active_alerts() {
        let mut collector = TelemetryCollector::new().with_stale_after_seconds(15);
        let fresh = collector.update(live_snapshot(), 100);
        assert!(!fresh.stale);

        let mut bridge = AlertBridge::new();
        let raised = bridge.evaluate_bundle(&settings(), &fresh, 0, 12 * 60);
        assert_eq!(raised.status.active.len(), 4);
        assert_eq!(raised.notifications.len(), 4);

        let stale = TelemetryCollector::new()
            .with_stale_after_seconds(15)
            .update(live_snapshot(), 130);
        assert!(stale.stale);
        assert_eq!(extract_alert_input(&stale), AlertInput::default());

        let output = bridge.evaluate_bundle(&settings(), &stale, 30_000, 12 * 60);
        assert!(output.status.active.is_empty());
        assert_eq!(output.events.len(), 4);
        assert!(output
            .events
            .iter()
            .all(|event| { event.transition == AlertTransition::Resolved && !event.notify }));
        assert_eq!(output.notifications.len(), 4);
        assert!(output
            .notifications
            .iter()
            .all(|request| request.kind == NotificationRequestKind::Clear));
    }

    #[test]
    fn disk_free_uses_the_fullest_fixed_drive_and_ignores_other_drives() {
        let drives = vec![
            drive("C:", DriveKind::Fixed, 1000, 50),
            drive("D:", DriveKind::Fixed, 1000, 400),
            drive("E:", DriveKind::Removable, 1000, 0),
            drive("F:", DriveKind::Remote, 1000, 1),
            drive("G:", DriveKind::CdRom, 1000, 0),
            drive("H:", DriveKind::RamDisk, 1000, 2),
            drive("I:", DriveKind::Fixed, 0, 0),
            DriveSample {
                letter: "J:".to_string(),
                kind: DriveKind::Fixed,
                total_bytes: Some(1000),
                free_bytes: None,
                used_bytes: None,
                error: None,
            },
        ];
        let first = snapshot(100, None, None, drives, PowerSnapshot::default());
        let bundle = TelemetryCollector::new().update(first, 100);
        assert_eq!(extract_alert_input(&bundle).disk_free_percent, Some(5.0));

        let only_removable = TelemetryCollector::new().update(
            snapshot(
                100,
                None,
                None,
                vec![drive("E:", DriveKind::Removable, 1000, 0)],
                PowerSnapshot::default(),
            ),
            100,
        );
        assert_eq!(extract_alert_input(&only_removable).disk_free_percent, None);

        let no_usable_capacity = TelemetryCollector::new().update(
            snapshot(
                100,
                None,
                None,
                vec![drive("C:", DriveKind::Fixed, 0, 0)],
                PowerSnapshot::default(),
            ),
            100,
        );
        assert_eq!(
            extract_alert_input(&no_usable_capacity).disk_free_percent,
            None
        );
    }

    #[test]
    fn disabled_settings_clear_active_alerts_and_send_no_new_notifications() {
        let input = AlertInput {
            memory_used_percent: Some(95.0),
            ..AlertInput::default()
        };
        let mut enabled = settings();
        let mut bridge = AlertBridge::new();
        let raised = bridge.evaluate(&enabled, &input, 0, 12 * 60);
        assert_eq!(raised.status.active.len(), 1);
        assert_eq!(raised.notifications.len(), 1);

        enabled.enabled = false;
        let disabled = bridge.evaluate(&enabled, &input, 1_000, 12 * 60);
        assert!(!disabled.status.enabled);
        assert!(disabled.status.active.is_empty());
        assert!(bridge.active_kinds().is_empty());
        assert_eq!(disabled.events.len(), 1);
        assert_eq!(disabled.events[0].transition, AlertTransition::Resolved);
        assert!(!disabled.events[0].notify);
        assert_eq!(disabled.notifications.len(), 1);
        assert_eq!(
            disabled.notifications[0].kind,
            NotificationRequestKind::Clear
        );

        let steady = bridge.evaluate(&enabled, &input, 2_000, 12 * 60);
        assert!(steady.events.is_empty());
        assert!(steady.status.active.is_empty());
        assert!(steady.notifications.is_empty());

        let mut fresh = AlertBridge::new();
        let never = fresh.evaluate(&enabled, &input, 0, 12 * 60);
        assert!(never.events.is_empty());
        assert!(!never.status.enabled);
        assert!(never.status.active.is_empty());
        assert!(never.notifications.is_empty());
    }

    #[test]
    fn quiet_manual_and_window_keep_alerts_active_but_suppress_notifications() {
        let input = AlertInput {
            memory_used_percent: Some(95.0),
            ..AlertInput::default()
        };

        let mut manual = settings();
        manual.quiet_mode_manual = true;
        let mut bridge = AlertBridge::new();
        let output = bridge.evaluate(&manual, &input, 0, 12 * 60);
        assert_eq!(output.status.active.len(), 1);
        assert!(output.status.quiet.manual);
        assert!(output.status.quiet.active);
        assert!(output.quiet_for_rail());
        assert_eq!(output.events.len(), 1);
        assert!(!output.events[0].notify);
        assert!(output.notifications.is_empty());
        assert!(quiet_for_rail(&manual, 12 * 60));
        assert_eq!(
            bridge.quiet_for_rail(&manual, 12 * 60),
            quiet_state(&manual, 12 * 60).active
        );

        let mut windowed = settings();
        windowed.quiet_window = Some(QuietWindow {
            start_minute: 22 * 60,
            end_minute: 6 * 60,
        });
        for minute in [0u16, 6 * 60, 12 * 60, 22 * 60, 23 * 60] {
            assert_eq!(
                quiet_for_rail(&windowed, minute),
                windowed.is_quiet_at(minute)
            );
        }
        let overnight = quiet_state(&windowed, 23 * 60);
        assert!(overnight.window_active);
        assert!(overnight.active);
        assert!(!overnight.manual);
        assert!(quiet_for_rail(&windowed, 23 * 60));
        assert!(!quiet_for_rail(&windowed, 12 * 60));

        let mut quiet_bridge = AlertBridge::new();
        let quieted = quiet_bridge.evaluate(&windowed, &input, 0, 23 * 60);
        assert_eq!(quieted.status.active.len(), 1);
        assert!(quieted.events.iter().all(|event| !event.notify));
        assert!(quieted.notifications.is_empty());
        assert!(quieted.status.quiet.window_active);
        assert!(!quieted.status.quiet.manual);

        // Resolving a quiet alert still asks to clear any earlier balloon.
        let cleared = quiet_bridge.evaluate(&windowed, &AlertInput::default(), 1_000, 23 * 60);
        assert!(cleared.status.active.is_empty());
        assert_eq!(cleared.notifications.len(), 1);
        assert_eq!(
            cleared.notifications[0].kind,
            NotificationRequestKind::Clear
        );

        let mut loud_bridge = AlertBridge::new();
        let loud = loud_bridge.evaluate(&windowed, &input, 0, 12 * 60);
        assert_eq!(loud.status.active.len(), 1);
        assert!(loud.events[0].notify);
        assert_eq!(loud.notifications.len(), 1);
        assert!(!loud.status.quiet.active);
    }

    #[test]
    fn notifications_deduplicate_and_respect_cooldown() {
        let mut cfg = settings();
        cfg.cooldown_minutes = 1;
        let high = AlertInput {
            memory_used_percent: Some(95.0),
            ..AlertInput::default()
        };
        let low = AlertInput {
            memory_used_percent: Some(20.0),
            ..AlertInput::default()
        };
        let mut bridge = AlertBridge::new();

        let first = bridge.evaluate(&cfg, &high, 0, 12 * 60);
        assert_eq!(first.events.len(), 1);
        assert!(first.events[0].notify);
        assert_eq!(first.notifications.len(), 1);

        let steady = bridge.evaluate(&cfg, &high, 500, 12 * 60);
        assert!(steady.events.is_empty());
        assert!(steady.notifications.is_empty());
        assert_eq!(steady.status.active.len(), 1);

        let resolved = bridge.evaluate(&cfg, &low, 10_000, 12 * 60);
        assert_eq!(resolved.events[0].transition, AlertTransition::Resolved);
        assert_eq!(resolved.notifications.len(), 1);
        assert_eq!(
            resolved.notifications[0].kind,
            NotificationRequestKind::Clear
        );

        let reraised = bridge.evaluate(&cfg, &high, 20_000, 12 * 60);
        assert_eq!(reraised.events[0].transition, AlertTransition::Raised);
        assert!(!reraised.events[0].notify);
        assert!(reraised.notifications.is_empty());
        assert_eq!(reraised.status.active.len(), 1);

        bridge.evaluate(&cfg, &low, 30_000, 12 * 60);
        let third = bridge.evaluate(&cfg, &high, 60_000, 12 * 60);
        assert!(third.events[0].notify);
        assert_eq!(third.notifications.len(), 1);
        assert_eq!(third.notifications[0].kind, NotificationRequestKind::Show);
    }

    #[test]
    fn acknowledge_clears_one_alert_and_reset_clears_all_and_cooldown() {
        let cfg = settings();
        let high = AlertInput {
            memory_used_percent: Some(95.0),
            disk_free_percent: Some(5.0),
            ..AlertInput::default()
        };
        let mut bridge = AlertBridge::new();
        let first = bridge.evaluate(&cfg, &high, 0, 12 * 60);
        assert_eq!(first.status.active.len(), 2);
        assert_eq!(first.notifications.len(), 2);

        let clear = bridge
            .acknowledge(AlertKind::MemoryPressure)
            .expect("acknowledging a clear request");
        assert_eq!(clear.kind, NotificationRequestKind::Clear);
        assert_eq!(clear.alert, AlertKind::MemoryPressure);
        assert!(bridge.is_acknowledged(AlertKind::MemoryPressure));
        assert!(!bridge.is_acknowledged(AlertKind::LowDisk));
        assert!(bridge.acknowledge(AlertKind::MemoryPressure).is_none());
        assert!(bridge.acknowledge(AlertKind::BatteryLow).is_none());
        let memory = bridge
            .status()
            .active
            .iter()
            .find(|alert| alert.kind == AlertKind::MemoryPressure)
            .expect("memory alert");
        assert!(memory.acknowledged);
        let disk = bridge
            .status()
            .active
            .iter()
            .find(|alert| alert.kind == AlertKind::LowDisk)
            .expect("disk alert");
        assert!(!disk.acknowledged);

        let steady = bridge.evaluate(&cfg, &high, 500, 12 * 60);
        assert!(steady.events.is_empty());
        assert!(steady.notifications.is_empty());
        assert!(
            steady
                .status
                .active
                .iter()
                .find(|alert| alert.kind == AlertKind::MemoryPressure)
                .expect("memory alert")
                .acknowledged
        );

        let cleared = bridge.reset();
        assert_eq!(cleared.len(), 2);
        assert!(cleared
            .iter()
            .all(|request| request.kind == NotificationRequestKind::Clear));
        assert!(bridge.active_kinds().is_empty());
        assert!(bridge.status().active.is_empty());
        assert!(!bridge.is_acknowledged(AlertKind::MemoryPressure));

        let again = bridge.evaluate(&cfg, &high, 1_000, 12 * 60);
        assert_eq!(again.status.active.len(), 2);
        assert!(again.events.iter().all(|event| event.notify));
        assert_eq!(again.notifications.len(), 2);

        let all = bridge.acknowledge_all();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].kind, NotificationRequestKind::Clear);
        assert_eq!(all[1].kind, NotificationRequestKind::Clear);
        assert!(bridge.acknowledge_all().is_empty());
    }

    #[test]
    fn settings_thresholds_and_hysteresis_drive_the_evaluator() {
        let mut cfg = settings();
        cfg.memory_used_threshold_percent = 50.0;
        cfg.memory_used_hysteresis = 5.0;
        cfg.cooldown_minutes = 0;
        let mut bridge = AlertBridge::new();

        let at = AlertInput {
            memory_used_percent: Some(50.0),
            ..AlertInput::default()
        };
        let raised = bridge.evaluate(&cfg, &at, 0, 12 * 60);
        assert_eq!(raised.status.active.len(), 1);
        assert_eq!(raised.status.active[0].threshold, 50.0);
        assert_eq!(raised.status.active[0].value, 50.0);

        let inside = AlertInput {
            memory_used_percent: Some(46.0),
            ..AlertInput::default()
        };
        let steady = bridge.evaluate(&cfg, &inside, 1_000, 12 * 60);
        assert!(steady.events.is_empty());
        assert_eq!(steady.status.active.len(), 1);

        let below = AlertInput {
            memory_used_percent: Some(44.0),
            ..AlertInput::default()
        };
        let resolved = bridge.evaluate(&cfg, &below, 2_000, 12 * 60);
        assert_eq!(resolved.events.len(), 1);
        assert!(resolved.status.active.is_empty());
    }

    #[test]
    fn notification_builder_handles_raised_quiet_and_resolved_events() {
        let alert = ActiveAlert {
            kind: AlertKind::MemoryPressure,
            name: AlertKind::MemoryPressure.name(),
            severity: AlertSeverity::Critical,
            value: 91.0,
            threshold: 85.0,
            message: alert_message(AlertKind::MemoryPressure, 91.0, 85.0),
            acknowledged: false,
        };
        let raised_loud = AlertEvent {
            kind: AlertKind::MemoryPressure,
            transition: AlertTransition::Raised,
            severity: AlertSeverity::Critical,
            notify: true,
        };
        let raised_quiet = AlertEvent {
            notify: false,
            ..raised_loud
        };
        let resolved = AlertEvent {
            transition: AlertTransition::Resolved,
            notify: false,
            ..raised_loud
        };
        let active = vec![alert.clone()];

        let shows = build_notification_requests(&[raised_loud], &active, true);
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0].kind, NotificationRequestKind::Show);
        assert_eq!(shows[0].alert, AlertKind::MemoryPressure);
        assert_eq!(shows[0].title, "Memory pressure");
        assert_eq!(shows[0].body, alert.message);
        assert!(build_notification_requests(&[raised_loud], &active, false).is_empty());
        assert!(build_notification_requests(&[raised_quiet], &active, true).is_empty());

        let clears = build_notification_requests(&[resolved], &active, true);
        assert_eq!(clears.len(), 1);
        assert_eq!(clears[0].kind, NotificationRequestKind::Clear);
        assert_eq!(clears[0].title, "Memory pressure");
        assert!(clears[0].body.is_empty());
        let clears_off = build_notification_requests(&[resolved], &[], false);
        assert_eq!(clears_off.len(), 1);
        assert_eq!(clears_off[0].kind, NotificationRequestKind::Clear);
    }

    struct RecordingNotifier {
        sent: Vec<NotificationRequest>,
        accept: bool,
    }

    impl TrayNotifier for RecordingNotifier {
        fn send(&mut self, request: &NotificationRequest) -> bool {
            self.sent.push(request.clone());
            self.accept
        }
    }

    #[test]
    fn notifications_deliver_through_the_notifier_seam_without_the_os() {
        let requests = vec![
            NotificationRequest::clear(AlertKind::LowDisk),
            NotificationRequest {
                kind: NotificationRequestKind::Show,
                alert: AlertKind::MemoryPressure,
                title: "Memory pressure".to_string(),
                body: "Memory is 95% in use (threshold 85%).".to_string(),
            },
        ];
        let mut notifier = RecordingNotifier {
            sent: Vec::new(),
            accept: true,
        };
        assert_eq!(deliver_notifications(&mut notifier, &requests), 2);
        assert_eq!(notifier.sent, requests);

        let mut rejecting = RecordingNotifier {
            sent: Vec::new(),
            accept: false,
        };
        assert_eq!(deliver_notifications(&mut rejecting, &requests), 0);
        assert_eq!(rejecting.sent.len(), 2);

        let mut count = 0usize;
        {
            let mut closure = |_request: &NotificationRequest| {
                count += 1;
                true
            };
            assert_eq!(deliver_notifications(&mut closure, &requests), 2);
        }
        assert_eq!(count, 2);

        // A null tray window is refused before any Win32 call.
        let mut balloon = TrayBalloonNotifier::new(HWND::default(), 1);
        assert!(!balloon.send(&requests[0]));
    }

    #[test]
    fn local_minute_helpers_map_clock_fields_without_reading_the_os() {
        assert_eq!(minute_of_day(0, 0), 0);
        assert_eq!(minute_of_day(12, 30), 12 * 60 + 30);
        assert_eq!(minute_of_day(23, 59), 1439);
        assert_eq!(minute_of_day(24, 10), 10);
        assert_eq!(minute_of_day(25, 70), 60 + 59);
    }
}
