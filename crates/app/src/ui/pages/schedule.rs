//! Schedule page: calendar of recorded runs, selected-day history, upcoming
//! schedule eligibility and the full schedule editor.
//!
//! The Schedule page owns its own calendar state through the shell: month
//! browsing, Today and day selection are wired to `PageCommand` variants and
//! persisted in session UI state so the selected day's runs update live.

use std::time::SystemTime;

use norlith_core::operations::{MemoryOperation, MemoryOperationCatalog};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD;

use crate::activity_store::ActivityRecord;
use crate::state::{PageCommand, PROTECTED_PROCESS_CANDIDATES};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, height, inset, rect, segment_rect, width, ButtonKind, Canvas, ChipTone,
};

use super::{
    add_hit, clip_rect, command_hit, draw_card_title, draw_command_button_icon, draw_message,
    draw_page_heading, page_header_layout, paint_icon_button_feedback, screen_rect,
    with_card_entrance, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const CALENDAR_ROW_COUNT: usize = 6;
const CALENDAR_COLUMN_COUNT: usize = 7;
const CALENDAR_CELL_HEIGHT: f32 = 44.0;
const CALENDAR_CELL_GAP: f32 = 4.0;
const CAPTION_LINE_HEIGHT: f32 = 16.0;
const SELECTED_ROW_HEIGHT: f32 = 58.0;
const SELECTED_MESSAGE_HEIGHT: f32 = 48.0;
const UPCOMING_ROW_HEIGHT: f32 = 70.0;
const UPCOMING_MESSAGE_HEIGHT: f32 = 46.0;
const TOGGLE_ROW_HEIGHT: f32 = 56.0;
const SEGMENT_ROW_HEIGHT: f32 = 64.0;
const ADJUST_ROW_HEIGHT: f32 = 48.0;
const BUTTON_HEIGHT: f32 = 36.0;
const NOTE_HEIGHT: f32 = 36.0;
const EDITOR_EMPTY_MESSAGE_HEIGHT: f32 = 32.0;

const WEEKDAY_LABELS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAY_NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const CALENDAR_SUBTITLE: &str =
    "Recorded runs from Activity and projected interval slots while the app is running.";
const CALENDAR_LEGEND: &str =
    "Dots: recorded runs (ok, partial, failed; up to five). Ring: projected interval slot.";
const CALENDAR_NAVIGATION_NOTE: &str =
    "Use the arrows to browse months, Today to return, and click a date to see its recorded runs.";
const CALENDAR_UNAVAILABLE_MESSAGE: &str =
    "The local date is unavailable, so the calendar cannot be shown.";
const SCHEDULE_DISCLOSURE: &str =
    "In-app interval and low-memory monitoring runs only while the cleaner is running.";
const SELECTED_SUBTITLE_FALLBACK: &str =
    "Recorded runs are read from local Activity for the selected day only.";
const SELECTED_SUBTITLE_SUFFIX: &str = "recorded runs from local Activity for this day only.";
const SELECTED_EMPTY_MESSAGE: &str =
    "No runs recorded on the selected day. Calendar dots and this list come only from Activity.";
const SELECTED_UNAVAILABLE_MESSAGE: &str =
    "The local date is unavailable; recorded runs cannot be grouped by day.";
const UPCOMING_SUBTITLE: &str =
    "Next eligibility per enabled schedule. Interval times are projections while the app runs.";
const UPCOMING_EMPTY_MESSAGE: &str =
    "No upcoming runs. Add a schedule or enable a valid one to see next eligibility.";
const EDITOR_SUBTITLE: &str =
    "Named schedules for cleanup runs; new schedules start disabled and run only while enabled.";
const EDITOR_EMPTY_MESSAGE: &str =
    "Add a schedule to choose operations, trigger, cooldown and protection.";
const SCHEDULE_TRIGGER_LABELS: [&str; 2] = ["Memory level", "Time-based"];
const SCHEDULE_TIME_LABELS: [&str; 2] = ["At sign-in", "Every interval"];

const SCHEDULE_CALENDAR_PREV_FOCUS: FocusId = FocusId::new("page-schedule-calendar-prev");
const SCHEDULE_CALENDAR_NEXT_FOCUS: FocusId = FocusId::new("page-schedule-calendar-next");
const SCHEDULE_CALENDAR_TODAY_FOCUS: FocusId = FocusId::new("page-schedule-calendar-today");
const SCHEDULE_PREV_FOCUS: FocusId = FocusId::new("page-schedule-prev");
const SCHEDULE_NEXT_FOCUS: FocusId = FocusId::new("page-schedule-next");
const SCHEDULE_ADD_FOCUS: FocusId = FocusId::new("page-schedule-add");
const SCHEDULE_REMOVE_FOCUS: FocusId = FocusId::new("page-schedule-remove");
const SCHEDULE_ENABLED_FOCUS: FocusId = FocusId::new("page-schedule-enabled");
const SCHEDULE_NAME_FOCUS: FocusId = FocusId::new("page-schedule-name");
const SCHEDULE_TRIGGER_FOCUS: [FocusId; 2] = [
    FocusId::new("page-schedule-kind-memory"),
    FocusId::new("page-schedule-kind-time"),
];
const SCHEDULE_TIME_FOCUS: [FocusId; 2] = [
    FocusId::new("page-schedule-time-sign-in"),
    FocusId::new("page-schedule-time-interval"),
];
const SCHEDULE_VALUE_MINUS_FOCUS: FocusId = FocusId::new("page-schedule-value-minus");
const SCHEDULE_VALUE_PLUS_FOCUS: FocusId = FocusId::new("page-schedule-value-plus");
const SCHEDULE_COOLDOWN_MINUS_FOCUS: FocusId = FocusId::new("page-schedule-cooldown-minus");
const SCHEDULE_COOLDOWN_PLUS_FOCUS: FocusId = FocusId::new("page-schedule-cooldown-plus");
const SCHEDULE_OP_FOCUS: [FocusId; 8] = [
    FocusId::new("page-schedule-operation-0"),
    FocusId::new("page-schedule-operation-1"),
    FocusId::new("page-schedule-operation-2"),
    FocusId::new("page-schedule-operation-3"),
    FocusId::new("page-schedule-operation-4"),
    FocusId::new("page-schedule-operation-5"),
    FocusId::new("page-schedule-operation-6"),
    FocusId::new("page-schedule-operation-7"),
];
const SCHEDULE_PROTECTED_FOCUS: [FocusId; 3] = [
    FocusId::new("page-schedule-protected-0"),
    FocusId::new("page-schedule-protected-1"),
    FocusId::new("page-schedule-protected-2"),
];

/// A local Gregorian calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScheduleDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl ScheduleDate {
    /// Builds a validated date; invalid months or days return `None`.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Month and year containing this date.
    pub fn month(self) -> ScheduleMonth {
        ScheduleMonth {
            year: self.year,
            month: self.month,
        }
    }
}

/// A calendar month without a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScheduleMonth {
    pub year: i32,
    pub month: u32,
}

impl ScheduleMonth {
    pub fn new(year: i32, month: u32) -> Option<Self> {
        (1..=12).contains(&month).then_some(Self { year, month })
    }
}

/// Visible month and selected day for the Schedule calendar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarState {
    pub visible_month: ScheduleMonth,
    pub selected_date: ScheduleDate,
    pub today: ScheduleDate,
}

impl CalendarState {
    /// Starts on the month containing `today` with `today` selected.
    pub fn new(today: ScheduleDate) -> Self {
        Self {
            visible_month: today.month(),
            selected_date: today,
            today,
        }
    }

    /// Moves the visible month while keeping the day of month when possible.
    pub fn navigate_month(&mut self, delta: i32) {
        let next = month_shift(self.visible_month, delta);
        let day = self
            .selected_date
            .day
            .min(days_in_month(next.year, next.month));
        self.visible_month = next;
        if let Some(date) = ScheduleDate::new(next.year, next.month, day) {
            self.selected_date = date;
        }
    }

    /// Moves the selected date by whole calendar days and follows its month.
    pub fn navigate_day(&mut self, delta: i64) {
        let next = add_calendar_days(self.selected_date, delta);
        self.selected_date = next;
        self.visible_month = next.month();
    }

    /// Selects a date and moves the visible month to match it.
    pub fn select_date(&mut self, date: ScheduleDate) {
        self.selected_date = date;
        self.visible_month = date.month();
    }

    /// Backtracks to today's date and month.
    pub fn go_to_today(&mut self) {
        self.selected_date = self.today;
        self.visible_month = self.today.month();
    }
}

/// One measured day cell in the six-week month grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalendarCellLayout {
    pub date: Option<ScheduleDate>,
    pub bounds: D2D_RECT_F,
}

/// Toggle row geometry inside the schedule editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleToggleRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub detail: D2D_RECT_F,
    pub toggle: D2D_RECT_F,
}

/// Segmented row geometry inside the schedule editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleSegmentRowLayout {
    pub label: D2D_RECT_F,
    pub control: D2D_RECT_F,
}

/// Minus/value/plus row geometry inside the schedule editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleAdjustRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub value: D2D_RECT_F,
    pub minus: D2D_RECT_F,
    pub plus: D2D_RECT_F,
}

/// Counts shown in one calendar day cell and used by the selected day summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarDaySummary {
    pub date: ScheduleDate,
    pub recorded_runs: usize,
    pub success_runs: usize,
    pub partial_runs: usize,
    pub failed_runs: usize,
    pub neutral_runs: usize,
    pub projected_slots: usize,
}

/// One enabled schedule's next eligibility statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpcomingEntry {
    pub schedule_index: usize,
    pub name: String,
    pub status: String,
    pub when: String,
    pub detail: String,
    pub tone: ChipTone,
}

/// Measured content-space geometry of the Schedule page.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleLayout {
    pub header: D2D_RECT_F,
    pub calendar_card: D2D_RECT_F,
    pub calendar_title: D2D_RECT_F,
    pub calendar_subtitle: D2D_RECT_F,
    pub calendar_prev: D2D_RECT_F,
    pub calendar_month_label: D2D_RECT_F,
    pub calendar_next: D2D_RECT_F,
    pub calendar_today: D2D_RECT_F,
    pub calendar_weekday_headers: [D2D_RECT_F; 7],
    pub calendar_cells: Vec<CalendarCellLayout>,
    pub calendar_legend: D2D_RECT_F,
    pub calendar_note: Option<D2D_RECT_F>,
    pub calendar_message: Option<D2D_RECT_F>,
    pub selected_card: D2D_RECT_F,
    pub selected_title: D2D_RECT_F,
    pub selected_subtitle: D2D_RECT_F,
    pub selected_note: Option<D2D_RECT_F>,
    pub selected_rows: Vec<D2D_RECT_F>,
    pub selected_message: Option<D2D_RECT_F>,
    pub upcoming_card: D2D_RECT_F,
    pub upcoming_title: D2D_RECT_F,
    pub upcoming_subtitle: D2D_RECT_F,
    pub upcoming_rows: Vec<D2D_RECT_F>,
    pub upcoming_message: Option<D2D_RECT_F>,
    pub editor_card: D2D_RECT_F,
    pub editor_title: D2D_RECT_F,
    pub editor_subtitle: D2D_RECT_F,
    pub schedule_disclosure: D2D_RECT_F,
    pub schedule_prev: D2D_RECT_F,
    pub schedule_next: D2D_RECT_F,
    pub schedule_position: D2D_RECT_F,
    pub schedule_add: D2D_RECT_F,
    pub schedule_remove: D2D_RECT_F,
    pub schedule_message: Option<D2D_RECT_F>,
    pub schedule_enabled_row: Option<ScheduleToggleRowLayout>,
    pub schedule_name_label: Option<D2D_RECT_F>,
    pub schedule_name_field: Option<D2D_RECT_F>,
    pub schedule_validation: Option<D2D_RECT_F>,
    pub schedule_trigger_row: Option<ScheduleSegmentRowLayout>,
    pub schedule_time_row: Option<ScheduleSegmentRowLayout>,
    pub schedule_value_row: Option<ScheduleAdjustRowLayout>,
    pub schedule_help: Option<D2D_RECT_F>,
    pub schedule_cooldown_row: Option<ScheduleAdjustRowLayout>,
    pub schedule_operations_label: Option<D2D_RECT_F>,
    pub schedule_operation_rows: [ScheduleToggleRowLayout; 8],
    pub schedule_protected_label: Option<D2D_RECT_F>,
    pub schedule_protected_rows: [ScheduleToggleRowLayout; 3],
    pub content_height: f32,
}

/// Whether `year` is a Gregorian leap year.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Number of days in a month; invalid months return zero.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Shifts a month by `delta` months, handling year boundaries and negative deltas.
pub fn month_shift(month: ScheduleMonth, delta: i32) -> ScheduleMonth {
    let total = i64::from(month.year) * 12 + i64::from(month.month - 1) + i64::from(delta);
    let year = total.div_euclid(12) as i32;
    let number = total.rem_euclid(12) as u32 + 1;
    ScheduleMonth {
        year,
        month: number,
    }
}

/// Zero-based Monday weekday index for a date (Monday = 0, Sunday = 6).
pub fn weekday_index(date: ScheduleDate) -> usize {
    (days_from_civil(date.year, date.month, date.day) + 3).rem_euclid(7) as usize
}

/// Moves a date by whole calendar days.
pub fn add_calendar_days(date: ScheduleDate, delta: i64) -> ScheduleDate {
    let days = days_from_civil(date.year, date.month, date.day).saturating_add(delta);
    let (year, month, day) = civil_from_days(days);
    ScheduleDate::new(year, month, day).unwrap_or(date)
}

/// Builds the fixed six-week, Monday-first month grid. Empty cells are `None`.
pub fn calendar_days(month: ScheduleMonth) -> Vec<Option<ScheduleDate>> {
    let mut cells = vec![None; CALENDAR_ROW_COUNT * CALENDAR_COLUMN_COUNT];
    let Some(first) = ScheduleDate::new(month.year, month.month, 1) else {
        return cells;
    };
    let offset = weekday_index(first);
    let count = days_in_month(month.year, month.month) as usize;
    for day in 1..=count {
        let index = offset + day - 1;
        if index >= cells.len() {
            break;
        }
        cells[index] = ScheduleDate::new(month.year, month.month, day as u32);
    }
    cells
}

/// Formats a month as `Month YYYY`.
pub fn format_month(month: ScheduleMonth) -> String {
    let name = MONTH_NAMES
        .get(month.month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Unknown");
    format!("{name} {}", month.year)
}

/// Formats a date as `YYYY-MM-DD`.
pub fn format_date(date: ScheduleDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// Formats a date as `Weekday, D Month YYYY`.
pub fn format_long_date(date: ScheduleDate) -> String {
    let weekday = WEEKDAY_NAMES
        .get(weekday_index(date))
        .copied()
        .unwrap_or("Unknown");
    let month = MONTH_NAMES
        .get(date.month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Unknown");
    format!("{weekday}, {} {month} {}", date.day, date.year)
}

/// Current Unix time in milliseconds from the system clock.
pub fn current_unix_ms() -> u64 {
    crate::activity_store::system_time_to_unix_ms(SystemTime::now())
}

/// Converts a Unix millisecond instant to a local calendar date.
pub fn local_date_for_unix_ms(unix_ms: u64) -> Option<ScheduleDate> {
    parse_local_date_prefix(&crate::clock::local_timestamp_ms(unix_ms))
}

/// Today's local calendar date, or `None` when the clock text cannot be parsed.
pub fn today_local_date() -> Option<ScheduleDate> {
    local_date_for_unix_ms(current_unix_ms())
}

fn parse_local_date_prefix(text: &str) -> Option<ScheduleDate> {
    let date_part = text.get(0..10)?;
    let mut parts = date_part.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    ScheduleDate::new(year, month, day)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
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
    (
        (year + if month <= 2 { 1 } else { 0 }) as i32,
        month as u32,
        day as u32,
    )
}

fn record_date(record: &ActivityRecord) -> Option<ScheduleDate> {
    local_date_for_unix_ms(record.finished_at_ms)
}

fn records_for_date(activity: &[ActivityRecord], date: ScheduleDate) -> Vec<&ActivityRecord> {
    activity
        .iter()
        .filter(|record| record_date(record) == Some(date))
        .collect()
}

fn recorded_dates(activity: &[ActivityRecord]) -> Vec<ScheduleDate> {
    activity.iter().filter_map(record_date).collect()
}

/// Initial calendar state from the local date and recorded Activity runs.
pub fn initial_calendar_state(activity: &[ActivityRecord]) -> Option<CalendarState> {
    let today = today_local_date()?;
    let mut state = CalendarState::new(today);
    let today_has_run = activity
        .iter()
        .any(|record| record_date(record) == Some(today));
    if !today_has_run {
        if let Some(date) = recorded_dates(activity)
            .into_iter()
            .filter(|date| date.year == today.year && date.month == today.month)
            .max()
        {
            state.selected_date = date;
        }
    }
    Some(state)
}

fn record_status(record: &ActivityRecord) -> (&'static str, ChipTone) {
    if record.succeeded_count == 0 && record.failed_count == 0 {
        ("No ops", ChipTone::Neutral)
    } else if record.failed_count == 0 {
        ("OK", ChipTone::Success)
    } else if record.succeeded_count == 0 {
        ("Failed", ChipTone::Danger)
    } else {
        ("Partial", ChipTone::Warning)
    }
}

fn signed_bytes(change: i64) -> String {
    if change >= 0 {
        format!(
            "+{}",
            norlith_core::memory::MemoryDisplay::format_bytes(change as u64)
        )
    } else {
        format!(
            "-{}",
            norlith_core::memory::MemoryDisplay::format_bytes(change.unsigned_abs())
        )
    }
}

fn format_clock_ms(ms: u64) -> String {
    let full = crate::clock::local_timestamp_ms(ms);
    full.split_once(' ')
        .map(|(_, time)| time.to_string())
        .unwrap_or(full)
}

fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1_000.0)
    }
}

fn schedule_trigger_summary(trigger: ScheduleTrigger, cooldown_minutes: u32) -> String {
    let trigger_text = match trigger {
        ScheduleTrigger::SignIn => "Runs at sign-in".to_string(),
        ScheduleTrigger::Interval { minutes } => format!("Every {minutes} min"),
        ScheduleTrigger::LowMemory { threshold_percent } => {
            format!("Memory at or above {threshold_percent:.0}%")
        }
    };
    if cooldown_minutes == 0 {
        trigger_text
    } else {
        format!("{trigger_text}, {cooldown_minutes} min cooldown")
    }
}

fn schedule_trigger_index(trigger: ScheduleTrigger) -> usize {
    match trigger {
        ScheduleTrigger::LowMemory { .. } => 0,
        ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. } => 1,
    }
}

fn schedule_time_index(trigger: ScheduleTrigger) -> usize {
    match trigger {
        ScheduleTrigger::Interval { .. } => 1,
        _ => 0,
    }
}

fn schedule_trigger_help(trigger: ScheduleTrigger) -> String {
    match trigger {
        ScheduleTrigger::LowMemory { threshold_percent } => format!(
            "Runs when memory use is at or above {threshold_percent:.0}% while the app is running."
        ),
        ScheduleTrigger::Interval { minutes } => {
            format!("Runs every {minutes} minutes while the app is running.")
        }
        ScheduleTrigger::SignIn => "Runs at sign-in while the app is running.".to_string(),
    }
}

fn schedule_position_text(selected: Option<usize>, total: usize) -> String {
    match selected {
        Some(index) if total > 0 => format!("Schedule {} of {total}", index + 1),
        _ => "No schedules yet".to_string(),
    }
}

fn schedule_validation_message(schedule: &CleanupSchedule, draft: Option<&str>) -> Option<String> {
    let mut candidate = schedule.clone();
    if let Some(draft) = draft {
        candidate.name = draft.to_string();
    }
    candidate.validate().err().map(|error| error.to_string())
}

/// Next eligible time for an enabled, valid interval schedule.
///
/// A schedule with no recorded run is eligible at the next evaluation, so its
/// slot is the current instant rather than an invented clock time. Overdue
/// schedules are also due now. Future slots are projections from the stored
/// last run and use the larger of interval and cooldown.
pub fn next_interval_slot_ms(schedule: &CleanupSchedule, now_unix_ms: u64) -> Option<u64> {
    if !schedule.enabled || schedule.validate().is_err() {
        return None;
    }
    let ScheduleTrigger::Interval { minutes } = schedule.trigger else {
        return None;
    };
    let interval_ms = u64::from(minutes).saturating_mul(60_000);
    let cooldown_ms = u64::from(schedule.cooldown_minutes).saturating_mul(60_000);
    let gap = interval_ms.max(cooldown_ms).max(1);
    match schedule.last_run_ms {
        Some(last) => {
            let due = last.saturating_add(gap);
            Some(if due <= now_unix_ms { now_unix_ms } else { due })
        }
        None => Some(now_unix_ms),
    }
}

/// Counts recorded runs and projected interval slots for one calendar day.
pub fn calendar_day_summary(
    date: ScheduleDate,
    activity: &[ActivityRecord],
    schedules: &[CleanupSchedule],
    now_unix_ms: u64,
) -> CalendarDaySummary {
    let mut summary = CalendarDaySummary {
        date,
        recorded_runs: 0,
        success_runs: 0,
        partial_runs: 0,
        failed_runs: 0,
        neutral_runs: 0,
        projected_slots: 0,
    };
    for record in records_for_date(activity, date) {
        summary.recorded_runs += 1;
        match record_status(record).1 {
            ChipTone::Success => summary.success_runs += 1,
            ChipTone::Warning => summary.partial_runs += 1,
            ChipTone::Danger => summary.failed_runs += 1,
            ChipTone::Neutral | ChipTone::Accent => summary.neutral_runs += 1,
        }
    }
    for schedule in schedules {
        if let Some(slot) = next_interval_slot_ms(schedule, now_unix_ms) {
            if local_date_for_unix_ms(slot) == Some(date) {
                summary.projected_slots += 1;
            }
        }
    }
    summary
}

/// Builds the upcoming eligibility list from enabled schedules only.
pub fn upcoming_entries(schedules: &[CleanupSchedule], now_unix_ms: u64) -> Vec<UpcomingEntry> {
    let mut entries = Vec::new();
    for (index, schedule) in schedules.iter().enumerate() {
        if !schedule.enabled {
            continue;
        }
        let last_run = schedule
            .last_run_ms
            .map(|ms| format!("last run {}", crate::clock::local_timestamp_ms(ms)));
        let base_detail = format!(
            "{} operations | cooldown {} min | {} protected{}",
            schedule.operations.len(),
            schedule.cooldown_minutes,
            schedule.protected_process_names.len(),
            last_run
                .as_deref()
                .map(|text| format!(" | {text}"))
                .unwrap_or_default()
        );
        let (status, when, detail, tone) = match schedule.validate() {
            Err(error) => (
                "Not ready".to_string(),
                format!("Not ready: {error}"),
                base_detail,
                ChipTone::Danger,
            ),
            Ok(()) => match schedule.trigger {
                ScheduleTrigger::SignIn => (
                    "Sign-in".to_string(),
                    "At next sign-in launch".to_string(),
                    format!("Event-based at sign-in | {base_detail}"),
                    ChipTone::Accent,
                ),
                ScheduleTrigger::LowMemory { threshold_percent } => (
                    "Memory".to_string(),
                    format!("When memory is at or above {threshold_percent:.0}%"),
                    format!("Event-based while running | {base_detail}"),
                    ChipTone::Accent,
                ),
                ScheduleTrigger::Interval { minutes } => {
                    match next_interval_slot_ms(schedule, now_unix_ms) {
                        Some(slot) if slot <= now_unix_ms => (
                            "Due now".to_string(),
                            "Due now at next evaluation".to_string(),
                            format!("Every {minutes} min | {base_detail}"),
                            ChipTone::Warning,
                        ),
                        Some(slot) => (
                            "Projected".to_string(),
                            format!("Next projected: {}", crate::clock::local_timestamp_ms(slot)),
                            format!("Every {minutes} min | {base_detail}"),
                            ChipTone::Accent,
                        ),
                        None => (
                            "Not scheduled".to_string(),
                            "Not scheduled".to_string(),
                            base_detail,
                            ChipTone::Neutral,
                        ),
                    }
                }
            },
        };
        entries.push(UpcomingEntry {
            schedule_index: index,
            name: schedule.name.clone(),
            status,
            when,
            detail,
            tone,
        });
    }
    entries
}

fn toggle_row(y: f32, left: f32, right: f32) -> ScheduleToggleRowLayout {
    let row = rect(left, y, right, y + TOGGLE_ROW_HEIGHT);
    let toggle = rect((right - 44.0).max(left), y + 16.0, right, y + 40.0);
    let text_right = (toggle.left - SPACE_3).max(left);
    let label = rect(left, y + 8.0, text_right, y + 26.0);
    let detail = rect(left, y + 30.0, text_right, y + 46.0);
    ScheduleToggleRowLayout {
        row,
        label,
        detail,
        toggle,
    }
}

fn segment_row(y: f32, left: f32, right: f32) -> ScheduleSegmentRowLayout {
    ScheduleSegmentRowLayout {
        label: rect(left, y + 4.0, right, y + 22.0),
        control: rect(left, y + 28.0, right, y + 60.0),
    }
}

fn adjust_row(y: f32, left: f32, right: f32) -> ScheduleAdjustRowLayout {
    let row = rect(left, y, right, y + ADJUST_ROW_HEIGHT);
    let plus = rect((right - 32.0).max(left), y + 8.0, right, y + 40.0);
    let value = rect(
        (plus.left - SPACE_1 - 64.0).max(left),
        y + 8.0,
        (plus.left - SPACE_1).max(left),
        y + 40.0,
    );
    let minus = rect(
        (value.left - SPACE_1 - 32.0).max(left),
        y + 8.0,
        (value.left - SPACE_1).max(left),
        y + 40.0,
    );
    let label = rect(left, y + 8.0, (minus.left - SPACE_2).max(left), y + 40.0);
    ScheduleAdjustRowLayout {
        row,
        label,
        value,
        minus,
        plus,
    }
}

fn wrapped_caption_lines(text: &str, available_width: f32, max_lines: usize) -> Vec<String> {
    if text.is_empty() || available_width <= 0.0 || max_lines == 0 {
        return Vec::new();
    }
    let char_width = (TYPE_CAPTION * 0.62).max(1.0);
    let max_chars = ((available_width / char_width).floor() as usize).max(8);
    charts::wrap_lines(text, max_chars, max_lines)
}

fn wrapped_caption_height(text: &str, available_width: f32, max_lines: usize) -> f32 {
    let lines = wrapped_caption_lines(text, available_width, max_lines).len();
    (lines.max(1) as f32) * CAPTION_LINE_HEIGHT
}

fn selected_subtitle_text(calendar: Option<&CalendarState>) -> String {
    match calendar {
        Some(state) => format!(
            "{}: {SELECTED_SUBTITLE_SUFFIX}",
            format_long_date(state.selected_date)
        ),
        None => SELECTED_SUBTITLE_FALLBACK.to_string(),
    }
}

/// Lays out the Schedule page for explicit inputs; used by the context layout
/// and by pure layout tests.
pub fn layout_for(
    width: f32,
    calendar: Option<&CalendarState>,
    selected_run_count: usize,
    upcoming_count: usize,
    activity_notice: bool,
    has_schedule: bool,
    trigger: Option<ScheduleTrigger>,
) -> ScheduleLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let zero = rect(0.0, 0.0, 0.0, 0.0);
    let mut y = header.bottom + SECTION_GAP;

    // Calendar card.
    let calendar_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let calendar_subtitle = rect(
        inner_left,
        y + 38.0,
        inner_right,
        y + 38.0 + wrapped_caption_height(CALENDAR_SUBTITLE, inner_width, 3),
    );
    let mut calendar_y = calendar_subtitle.bottom + SPACE_2;
    let mut calendar_prev = zero;
    let mut calendar_month_label = zero;
    let mut calendar_next = zero;
    let mut calendar_today = zero;
    let mut calendar_weekday_headers = [zero; 7];
    let mut calendar_cells = Vec::new();
    let mut calendar_legend = zero;
    let calendar_note;
    let calendar_message;
    match calendar {
        Some(state) => {
            let nav_height = 32.0_f32.min(inner_width);
            let prev_width = 32.0_f32.min(inner_width);
            calendar_prev = rect(
                inner_left,
                calendar_y,
                inner_left + prev_width,
                calendar_y + nav_height,
            );
            let today_width = 56.0_f32.min((inner_width - prev_width).max(0.0));
            calendar_today = rect(
                (inner_right - today_width).max(inner_left),
                calendar_y,
                inner_right,
                calendar_y + nav_height,
            );
            let next_right = (calendar_today.left - SPACE_2).max(calendar_prev.right);
            let next_left = (next_right - prev_width).max(calendar_prev.right);
            calendar_next = rect(next_left, calendar_y, next_right, calendar_y + nav_height);
            let label_left = (calendar_prev.right + SPACE_2).min(calendar_next.left);
            let label_right = (calendar_next.left - SPACE_2).max(label_left);
            calendar_month_label =
                rect(label_left, calendar_y, label_right, calendar_y + nav_height);
            calendar_y += nav_height + SPACE_2;

            let cell_width =
                ((inner_width - CALENDAR_CELL_GAP * 6.0) / CALENDAR_COLUMN_COUNT as f32).max(0.0);
            let header_top = calendar_y;
            calendar_weekday_headers = std::array::from_fn(|column| {
                let left = inner_left + (cell_width + CALENDAR_CELL_GAP) * column as f32;
                rect(left, header_top, left + cell_width, header_top + 18.0)
            });
            calendar_y += 18.0 + SPACE_1;
            let grid_top = calendar_y;
            let days = calendar_days(state.visible_month);
            calendar_cells = days
                .into_iter()
                .enumerate()
                .map(|(index, date)| {
                    let column = index % CALENDAR_COLUMN_COUNT;
                    let row = index / CALENDAR_COLUMN_COUNT;
                    let left = inner_left + (cell_width + CALENDAR_CELL_GAP) * column as f32;
                    let top = grid_top + (CALENDAR_CELL_HEIGHT + CALENDAR_CELL_GAP) * row as f32;
                    CalendarCellLayout {
                        date,
                        bounds: rect(left, top, left + cell_width, top + CALENDAR_CELL_HEIGHT),
                    }
                })
                .collect();
            calendar_y = grid_top
                + CALENDAR_CELL_HEIGHT * CALENDAR_ROW_COUNT as f32
                + CALENDAR_CELL_GAP * (CALENDAR_ROW_COUNT as f32 - 1.0)
                + SPACE_2;
            let legend_height = wrapped_caption_height(CALENDAR_LEGEND, inner_width, 3);
            calendar_legend = rect(
                inner_left,
                calendar_y,
                inner_right,
                calendar_y + legend_height,
            );
            calendar_y = calendar_legend.bottom + SPACE_1;
            let note_height = wrapped_caption_height(CALENDAR_NAVIGATION_NOTE, inner_width, 3);
            let note = rect(
                inner_left,
                calendar_y,
                inner_right,
                calendar_y + note_height,
            );
            calendar_note = Some(note);
            calendar_y = note.bottom;
            calendar_message = None;
        }
        None => {
            let message = rect(inner_left, calendar_y, inner_right, calendar_y + 42.0);
            calendar_message = Some(message);
            calendar_note = None;
            calendar_y = message.bottom + SPACE_2;
        }
    }
    let calendar_card = rect(0.0, y, width, calendar_y + SPACE_4);
    y = calendar_card.bottom + SECTION_GAP;

    // Selected day card.
    let selected_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let selected_subtitle_content = selected_subtitle_text(calendar);
    let selected_subtitle = rect(
        inner_left,
        y + 38.0,
        inner_right,
        y + 38.0 + wrapped_caption_height(&selected_subtitle_content, inner_width, 3),
    );
    let mut selected_y = selected_subtitle.bottom + SPACE_2;
    let selected_note = if activity_notice {
        let bounds = rect(
            inner_left,
            selected_y,
            inner_right,
            selected_y + NOTE_HEIGHT,
        );
        selected_y = bounds.bottom + SPACE_2;
        Some(bounds)
    } else {
        None
    };
    let selected_rows: Vec<D2D_RECT_F> = (0..selected_run_count)
        .map(|index| {
            let top = selected_y + index as f32 * SELECTED_ROW_HEIGHT;
            rect(inner_left, top, inner_right, top + SELECTED_ROW_HEIGHT)
        })
        .collect();
    let selected_message = if selected_run_count == 0 {
        Some(rect(
            inner_left,
            selected_y,
            inner_right,
            selected_y + SELECTED_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let selected_body_bottom = selected_message
        .map(|bounds| bounds.bottom)
        .or_else(|| selected_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(selected_y);
    let selected_card = rect(0.0, y, width, selected_body_bottom + SPACE_4);
    y = selected_card.bottom + SECTION_GAP;

    // Upcoming runs card.
    let upcoming_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let upcoming_subtitle = rect(
        inner_left,
        y + 38.0,
        inner_right,
        y + 38.0 + wrapped_caption_height(UPCOMING_SUBTITLE, inner_width, 3),
    );
    let upcoming_top = upcoming_subtitle.bottom + SPACE_2;
    let upcoming_rows: Vec<D2D_RECT_F> = (0..upcoming_count)
        .map(|index| {
            let top = upcoming_top + index as f32 * UPCOMING_ROW_HEIGHT;
            rect(inner_left, top, inner_right, top + UPCOMING_ROW_HEIGHT)
        })
        .collect();
    let upcoming_message = if upcoming_count == 0 {
        Some(rect(
            inner_left,
            upcoming_top,
            inner_right,
            upcoming_top + UPCOMING_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let upcoming_body_bottom = upcoming_message
        .map(|bounds| bounds.bottom)
        .or_else(|| upcoming_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(upcoming_top);
    let upcoming_card = rect(0.0, y, width, upcoming_body_bottom + SPACE_4);
    y = upcoming_card.bottom + SECTION_GAP;

    // Schedule editor card, matching the Settings schedule editor conventions.
    let editor_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let editor_subtitle = rect(
        inner_left,
        y + 38.0,
        inner_right,
        y + 38.0 + wrapped_caption_height(EDITOR_SUBTITLE, inner_width, 3),
    );
    let mut editor_y = editor_subtitle.bottom + SPACE_2;
    let schedule_disclosure = rect(
        inner_left,
        editor_y,
        inner_right,
        editor_y + wrapped_caption_height(SCHEDULE_DISCLOSURE, inner_width, 3),
    );
    editor_y = schedule_disclosure.bottom + SPACE_2;
    let schedule_prev = rect(
        inner_left,
        editor_y,
        (inner_left + 36.0).min(inner_right),
        editor_y + BUTTON_HEIGHT,
    );
    let schedule_next = rect(
        (inner_right - 36.0).max(schedule_prev.right),
        editor_y,
        inner_right,
        editor_y + BUTTON_HEIGHT,
    );
    let position_left = (schedule_prev.right + SPACE_2).min(schedule_next.left);
    let position_right = (schedule_next.left - SPACE_2).max(position_left);
    let schedule_position = rect(
        position_left,
        editor_y,
        position_right,
        editor_y + BUTTON_HEIGHT,
    );
    editor_y += BUTTON_HEIGHT + SPACE_2;
    let half = ((inner_width - SPACE_2) / 2.0).max(0.0);
    let schedule_add = rect(
        inner_left,
        editor_y,
        (inner_left + half).min(inner_right),
        editor_y + BUTTON_HEIGHT,
    );
    let schedule_remove = rect(
        (schedule_add.right + SPACE_2).min(inner_right),
        editor_y,
        inner_right,
        editor_y + BUTTON_HEIGHT,
    );
    editor_y += BUTTON_HEIGHT;

    let columns = if inner_width >= 560.0 { 2 } else { 1 };
    let col_gap = SPACE_3;
    let col_width = ((inner_width - col_gap * (columns as f32 - 1.0)) / columns as f32).max(0.0);
    let schedule_message;
    let schedule_enabled_row;
    let schedule_name_label;
    let schedule_name_field;
    let schedule_validation;
    let schedule_trigger_row;
    let schedule_time_row;
    let schedule_value_row;
    let schedule_help;
    let schedule_cooldown_row;
    let schedule_operations_label;
    let schedule_operation_rows;
    let schedule_protected_label;
    let schedule_protected_rows;
    if has_schedule {
        schedule_message = None;
        editor_y += SPACE_2;
        schedule_enabled_row = Some(toggle_row(editor_y, inner_left, inner_right));
        editor_y += TOGGLE_ROW_HEIGHT;
        schedule_name_label = Some(rect(inner_left, editor_y, inner_right, editor_y + 18.0));
        editor_y += 20.0;
        schedule_name_field = Some(rect(inner_left, editor_y, inner_right, editor_y + 34.0));
        editor_y += 38.0;
        schedule_validation = Some(rect(inner_left, editor_y, inner_right, editor_y + 16.0));
        editor_y += 22.0;
        schedule_trigger_row = Some(segment_row(editor_y, inner_left, inner_right));
        editor_y += SEGMENT_ROW_HEIGHT;
        let active_trigger = trigger.unwrap_or(ScheduleTrigger::SignIn);
        schedule_time_row = match active_trigger {
            ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. } => {
                let row = segment_row(editor_y, inner_left, inner_right);
                editor_y += SEGMENT_ROW_HEIGHT;
                Some(row)
            }
            ScheduleTrigger::LowMemory { .. } => None,
        };
        schedule_value_row = match active_trigger {
            ScheduleTrigger::SignIn => None,
            ScheduleTrigger::Interval { .. } | ScheduleTrigger::LowMemory { .. } => {
                let row = adjust_row(editor_y, inner_left, inner_right);
                editor_y += ADJUST_ROW_HEIGHT;
                Some(row)
            }
        };
        schedule_help = Some(rect(
            inner_left,
            editor_y + 2.0,
            inner_right,
            editor_y + 20.0,
        ));
        editor_y += 24.0;
        schedule_cooldown_row = Some(adjust_row(editor_y, inner_left, inner_right));
        editor_y += ADJUST_ROW_HEIGHT;
        schedule_operations_label = Some(rect(
            inner_left,
            editor_y + SPACE_1,
            inner_right,
            editor_y + SPACE_1 + 18.0,
        ));
        editor_y += 18.0 + SPACE_1 * 2.0;
        let operations_top = editor_y;
        schedule_operation_rows = std::array::from_fn(|index| {
            let column = index % columns;
            let line = index / columns;
            let left = inner_left + (col_width + col_gap) * column as f32;
            toggle_row(
                operations_top + TOGGLE_ROW_HEIGHT * line as f32,
                left,
                (left + col_width).min(inner_right),
            )
        });
        let operation_lines = 8usize.div_ceil(columns);
        editor_y = operations_top + TOGGLE_ROW_HEIGHT * operation_lines as f32;
        schedule_protected_label = Some(rect(
            inner_left,
            editor_y + SPACE_1,
            inner_right,
            editor_y + SPACE_1 + 18.0,
        ));
        editor_y += 18.0 + SPACE_1 * 2.0;
        let protected_top = editor_y;
        schedule_protected_rows = std::array::from_fn(|index| {
            let column = index % columns;
            let line = index / columns;
            let left = inner_left + (col_width + col_gap) * column as f32;
            toggle_row(
                protected_top + TOGGLE_ROW_HEIGHT * line as f32,
                left,
                (left + col_width).min(inner_right),
            )
        });
        let protected_lines = 3usize.div_ceil(columns);
        editor_y = protected_top + TOGGLE_ROW_HEIGHT * protected_lines as f32 + SPACE_2;
    } else {
        let message = rect(
            inner_left,
            editor_y + SPACE_2,
            inner_right,
            editor_y + SPACE_2 + EDITOR_EMPTY_MESSAGE_HEIGHT,
        );
        schedule_message = Some(message);
        editor_y = message.bottom;
        schedule_enabled_row = None;
        schedule_name_label = None;
        schedule_name_field = None;
        schedule_validation = None;
        schedule_trigger_row = None;
        schedule_time_row = None;
        schedule_value_row = None;
        schedule_help = None;
        schedule_cooldown_row = None;
        schedule_operations_label = None;
        schedule_protected_label = None;
        let placeholder = toggle_row(editor_y, inner_left, inner_right);
        schedule_operation_rows = [placeholder; 8];
        schedule_protected_rows = [placeholder; 3];
    }
    editor_y += SPACE_3;
    let editor_card = rect(0.0, y, width, editor_y);
    let content_height = editor_card.bottom + BOTTOM_PADDING;

    ScheduleLayout {
        header,
        calendar_card,
        calendar_title,
        calendar_subtitle,
        calendar_prev,
        calendar_month_label,
        calendar_next,
        calendar_today,
        calendar_weekday_headers,
        calendar_cells,
        calendar_legend,
        calendar_note,
        calendar_message,
        selected_card,
        selected_title,
        selected_subtitle,
        selected_note,
        selected_rows,
        selected_message,
        upcoming_card,
        upcoming_title,
        upcoming_subtitle,
        upcoming_rows,
        upcoming_message,
        editor_card,
        editor_title,
        editor_subtitle,
        schedule_disclosure,
        schedule_prev,
        schedule_next,
        schedule_position,
        schedule_add,
        schedule_remove,
        schedule_message,
        schedule_enabled_row,
        schedule_name_label,
        schedule_name_field,
        schedule_validation,
        schedule_trigger_row,
        schedule_time_row,
        schedule_value_row,
        schedule_help,
        schedule_cooldown_row,
        schedule_operations_label,
        schedule_operation_rows,
        schedule_protected_label,
        schedule_protected_rows,
        content_height,
    }
}

fn activity_notice_text(context: &PageContext<'_>) -> Option<String> {
    let warning = context.shell.activity_load_warning();
    let persistent = context.shell.activity_is_persistent();
    match (warning, persistent) {
        (Some(warning), true) => Some(format!("Activity file warning: {warning}")),
        (Some(warning), false) => Some(format!(
            "Memory-only activity ({warning}); runs are not saved."
        )),
        (None, false) => {
            Some("Memory-only activity: the diagnostic build does not save runs.".to_string())
        }
        (None, true) => None,
    }
}

/// Measures the Schedule page from the shell's current state.
pub fn layout(context: &PageContext<'_>) -> ScheduleLayout {
    let settings = context.shell.current_settings();
    let schedules = settings.schedules;
    let activity = context.shell.activity_records();
    let calendar = context.shell.schedule_calendar();
    let selected_run_count = calendar
        .as_ref()
        .map(|state| records_for_date(&activity, state.selected_date).len())
        .unwrap_or(0);
    let upcoming = upcoming_entries(&schedules, current_unix_ms());
    let selected = context.shell.selected_schedule();
    layout_for(
        context.content_width,
        calendar.as_ref(),
        selected_run_count,
        upcoming.len(),
        activity_notice_text(context).is_some(),
        selected.is_some(),
        selected.as_ref().map(|schedule| schedule.trigger),
    )
}

/// Content height of the Schedule page for the current shell state.
pub fn content_height(context: &PageContext<'_>) -> f32 {
    layout(context).content_height
}

fn draw_wrapped_caption(canvas: &Canvas<'_>, bounds: D2D_RECT_F, text: &str, max_lines: usize) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    for (index, line) in wrapped_caption_lines(text, width(bounds), max_lines)
        .iter()
        .enumerate()
    {
        let top = bounds.top + index as f32 * CAPTION_LINE_HEIGHT;
        if top >= bounds.bottom {
            break;
        }
        let line_bounds = rect(
            bounds.left,
            top,
            bounds.right,
            (top + CAPTION_LINE_HEIGHT).min(bounds.bottom),
        );
        canvas.text_caption(
            &charts::fit_text(line, width(line_bounds), TYPE_CAPTION),
            line_bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

fn draw_calendar_cell(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    cell: &CalendarCellLayout,
    state: &CalendarState,
    activity: &[ActivityRecord],
    schedules: &[CleanupSchedule],
    now_unix_ms: u64,
) {
    let Some(date) = cell.date else {
        return;
    };
    let bounds = screen_rect(context.viewport, cell.bounds, context.scroll_offset);
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let summary = calendar_day_summary(date, activity, schedules, now_unix_ms);
    let selected = date == state.selected_date;
    let today = date == state.today;
    if selected {
        canvas.fill_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.accent_soft));
    }
    if selected {
        canvas.stroke_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.accent), 1.5);
    } else if today {
        canvas.stroke_round(
            bounds,
            RADIUS_SMALL,
            brush_ref(&canvas.brushes.border_strong),
            1.0,
        );
    }
    if summary.projected_slots > 0 {
        canvas.stroke_round(
            inset(bounds, 1.5, 1.5),
            RADIUS_SMALL,
            brush_ref(&canvas.brushes.accent),
            1.5,
        );
    }
    let date_bounds = rect(
        bounds.left + SPACE_1,
        bounds.top + 4.0,
        (bounds.right - SPACE_1).max(bounds.left),
        bounds.top + 22.0,
    );
    let date_brush = if today && !selected {
        brush_ref(&canvas.brushes.accent)
    } else {
        brush_ref(&canvas.brushes.ink)
    };
    canvas.text_centered(
        &date.day.to_string(),
        date_bounds,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        date_brush,
    );
    let visible_dots = summary.recorded_runs.min(5);
    if visible_dots == 0 {
        return;
    }
    let spacing = 8.0;
    let start_x = bounds.left + (width(bounds) - spacing * (visible_dots as f32 - 1.0)) / 2.0;
    let cy = bounds.top + 32.0;
    let mut drawn = 0usize;
    for (count, brush) in [
        (summary.success_runs, brush_ref(&canvas.brushes.mint)),
        (summary.partial_runs, brush_ref(&canvas.brushes.amber)),
        (summary.failed_runs, brush_ref(&canvas.brushes.rose)),
        (summary.neutral_runs, brush_ref(&canvas.brushes.muted)),
    ] {
        for _ in 0..count {
            if drawn >= visible_dots {
                break;
            }
            let cx = start_x + spacing * drawn as f32;
            canvas.fill_circle(cx, cy, 2.4, brush);
            drawn += 1;
        }
    }
}

fn draw_calendar_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &ScheduleLayout,
    calendar: Option<&CalendarState>,
    activity: &[ActivityRecord],
    schedules: &[CleanupSchedule],
    now_unix_ms: u64,
) {
    let card = screen_rect(
        context.viewport,
        measured.calendar_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.calendar_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Calendar, title, "Schedule calendar");
    let subtitle = screen_rect(
        context.viewport,
        measured.calendar_subtitle,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, subtitle, CALENDAR_SUBTITLE, 3);
    let Some(state) = calendar else {
        if let Some(message) = measured.calendar_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                CALENDAR_UNAVAILABLE_MESSAGE,
                true,
            );
        }
        return;
    };
    let prev = screen_rect(
        context.viewport,
        measured.calendar_prev,
        context.scroll_offset,
    );
    paint_icon_button_feedback(
        canvas,
        context,
        prev,
        Icon::ChevronLeft,
        ButtonKind::Secondary,
        Action::Command(PageCommand::PreviousScheduleMonth),
        Some(SCHEDULE_CALENDAR_PREV_FOCUS),
        true,
    );
    let next = screen_rect(
        context.viewport,
        measured.calendar_next,
        context.scroll_offset,
    );
    paint_icon_button_feedback(
        canvas,
        context,
        next,
        Icon::ChevronRight,
        ButtonKind::Secondary,
        Action::Command(PageCommand::NextScheduleMonth),
        Some(SCHEDULE_CALENDAR_NEXT_FOCUS),
        true,
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.calendar_today,
        Icon::Calendar,
        "Today",
        ButtonKind::Secondary,
        Action::Command(PageCommand::ScheduleToday),
        Some(SCHEDULE_CALENDAR_TODAY_FOCUS),
        true,
    );
    let month_bounds = screen_rect(
        context.viewport,
        measured.calendar_month_label,
        context.scroll_offset,
    );
    let month = format_month(state.visible_month);
    canvas.text_centered(
        &charts::fit_text(&month, width(month_bounds), TYPE_SMALL),
        month_bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        brush_ref(&canvas.brushes.ink),
    );
    for (column, bounds) in measured.calendar_weekday_headers.iter().enumerate() {
        let Some(label) = WEEKDAY_LABELS.get(column) else {
            continue;
        };
        let bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        canvas.text_centered(
            &charts::fit_text(label, width(bounds), TYPE_CAPTION),
            bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            brush_ref(&canvas.brushes.muted),
        );
    }
    for cell in &measured.calendar_cells {
        draw_calendar_cell(
            canvas,
            context,
            cell,
            state,
            activity,
            schedules,
            now_unix_ms,
        );
    }
    let legend = screen_rect(
        context.viewport,
        measured.calendar_legend,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, legend, CALENDAR_LEGEND, 3);
    if let Some(note) = measured.calendar_note {
        let note = screen_rect(context.viewport, note, context.scroll_offset);
        draw_wrapped_caption(canvas, note, CALENDAR_NAVIGATION_NOTE, 3);
    }
}

fn selected_record_summary(record: &ActivityRecord) -> String {
    let total = record.succeeded_count + record.failed_count;
    format!(
        "{} of {} operations succeeded | duration {} | memory {} | started {}",
        record.succeeded_count,
        total,
        format_duration_ms(record.elapsed_ms),
        signed_bytes(record.available_change_bytes()),
        format_clock_ms(record.started_at_ms)
    )
}

fn draw_selected_run_row(canvas: &Canvas<'_>, record: &ActivityRecord, row_bounds: D2D_RECT_F) {
    let (status, tone) = record_status(record);
    let chip_width = charts::badge_width(status).min(width(row_bounds));
    let chip_bounds = rect(
        row_bounds.right - chip_width,
        row_bounds.top + 6.0,
        row_bounds.right,
        row_bounds.top + 24.0,
    );
    let heading_bounds = rect(
        row_bounds.left,
        row_bounds.top + 7.0,
        (chip_bounds.left - SPACE_2).max(row_bounds.left),
        row_bounds.top + 25.0,
    );
    let heading = format!(
        "{} - {}",
        record.source.label(),
        format_clock_ms(record.finished_at_ms)
    );
    canvas.text_small(
        &charts::fit_text(&heading, width(heading_bounds), TYPE_SMALL),
        heading_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    if width(chip_bounds) > 0.0 {
        canvas.chip(chip_bounds, status, tone);
    }
    let detail_bounds = rect(
        row_bounds.left,
        row_bounds.top + 29.0,
        row_bounds.right,
        row_bounds.top + 47.0,
    );
    let summary = selected_record_summary(record);
    canvas.text_caption(
        &charts::fit_text(&summary, width(detail_bounds), TYPE_CAPTION),
        detail_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    canvas.line(
        row_bounds.left,
        row_bounds.bottom,
        row_bounds.right,
        row_bounds.bottom,
        1.0,
        brush_ref(&canvas.brushes.border),
    );
}

fn draw_selected_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &ScheduleLayout,
    calendar: Option<&CalendarState>,
    activity: &[ActivityRecord],
) {
    let card = screen_rect(
        context.viewport,
        measured.selected_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.selected_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title, "Selected day");
    let subtitle = screen_rect(
        context.viewport,
        measured.selected_subtitle,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, subtitle, &selected_subtitle_text(calendar), 3);
    if let Some(note) = measured.selected_note {
        let note = screen_rect(context.viewport, note, context.scroll_offset);
        let text = activity_notice_text(context).unwrap_or_default();
        draw_message(canvas, note, &text, true);
    }
    let records = calendar
        .map(|state| records_for_date(activity, state.selected_date))
        .unwrap_or_default();
    if records.is_empty() {
        if let Some(message) = measured.selected_message {
            let bounds = screen_rect(context.viewport, message, context.scroll_offset);
            if calendar.is_some() {
                draw_message(canvas, bounds, SELECTED_EMPTY_MESSAGE, false);
            } else {
                draw_message(canvas, bounds, SELECTED_UNAVAILABLE_MESSAGE, true);
            }
        }
        return;
    }
    for (record, row) in records.iter().zip(measured.selected_rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        draw_selected_run_row(canvas, record, row_bounds);
    }
}

fn draw_upcoming_row(canvas: &Canvas<'_>, entry: &UpcomingEntry, row_bounds: D2D_RECT_F) {
    let chip_width = charts::badge_width(&entry.status).min(width(row_bounds));
    let chip_bounds = rect(
        row_bounds.right - chip_width,
        row_bounds.top + 5.0,
        row_bounds.right,
        row_bounds.top + 23.0,
    );
    let name_bounds = rect(
        row_bounds.left,
        row_bounds.top + 6.0,
        (chip_bounds.left - SPACE_2).max(row_bounds.left),
        row_bounds.top + 24.0,
    );
    let name = if entry.name.trim().is_empty() {
        "(Unnamed schedule)"
    } else {
        entry.name.as_str()
    };
    canvas.text_small(
        &charts::fit_text(name, width(name_bounds), TYPE_SMALL),
        name_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    if width(chip_bounds) > 0.0 {
        canvas.chip(chip_bounds, &entry.status, entry.tone);
    }
    let when_bounds = rect(
        row_bounds.left,
        row_bounds.top + 27.0,
        row_bounds.right,
        row_bounds.top + 43.0,
    );
    let when_brush = if entry.tone == ChipTone::Danger {
        brush_ref(&canvas.brushes.amber)
    } else {
        brush_ref(&canvas.brushes.ink)
    };
    canvas.text_small(
        &charts::fit_text(&entry.when, width(when_bounds), TYPE_SMALL),
        when_bounds,
        when_brush,
    );
    let detail_bounds = rect(
        row_bounds.left,
        row_bounds.top + 45.0,
        row_bounds.right,
        row_bounds.top + 61.0,
    );
    canvas.text_caption(
        &charts::fit_text(&entry.detail, width(detail_bounds), TYPE_CAPTION),
        detail_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    canvas.line(
        row_bounds.left,
        row_bounds.bottom,
        row_bounds.right,
        row_bounds.bottom,
        1.0,
        brush_ref(&canvas.brushes.border),
    );
}

fn draw_upcoming_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &ScheduleLayout,
    entries: &[UpcomingEntry],
) {
    let card = screen_rect(
        context.viewport,
        measured.upcoming_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.upcoming_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title, "Upcoming runs");
    let subtitle = screen_rect(
        context.viewport,
        measured.upcoming_subtitle,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, subtitle, UPCOMING_SUBTITLE, 3);
    if entries.is_empty() {
        if let Some(message) = measured.upcoming_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                UPCOMING_EMPTY_MESSAGE,
                false,
            );
        }
        return;
    }
    for (entry, row) in entries.iter().zip(measured.upcoming_rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        draw_upcoming_row(canvas, entry, row_bounds);
    }
}

fn draw_toggle_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &ScheduleToggleRowLayout,
    label: &str,
    detail: &str,
    on: bool,
    action: Action,
    focus: FocusId,
    enabled: bool,
) {
    let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
    if enabled && context.hover == Some(action) {
        canvas.fill_round(
            row_bounds,
            RADIUS_SMALL,
            brush_ref(&canvas.brushes.card_hover),
        );
    }
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(if enabled {
            &canvas.brushes.ink
        } else {
            &canvas.brushes.faint
        }),
    );
    if !detail.is_empty() {
        let detail_bounds = screen_rect(context.viewport, row.detail, context.scroll_offset);
        canvas.text_caption(
            &charts::fit_text(detail, width(detail_bounds), TYPE_CAPTION),
            detail_bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let toggle_bounds = screen_rect(context.viewport, row.toggle, context.scroll_offset);
    let focused = enabled && context.focused == Some(focus);
    let target = if on { 1.0 } else { 0.0 };
    let thumb = context
        .motion
        .control_spring(focus.as_str(), target, context.now_ms);
    canvas.toggle(toggle_bounds, on, thumb, focused);
}

fn draw_adjust_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &ScheduleAdjustRowLayout,
    label: &str,
    value: &str,
    minus_action: Action,
    plus_action: Action,
    minus_focus: FocusId,
    plus_focus: FocusId,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(value, width(value_bounds), TYPE_SMALL),
        value_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let minus_bounds = screen_rect(context.viewport, row.minus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        minus_bounds,
        Icon::Minus,
        ButtonKind::Secondary,
        minus_action,
        Some(minus_focus),
        true,
    );
    let plus_bounds = screen_rect(context.viewport, row.plus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        plus_bounds,
        Icon::Plus,
        ButtonKind::Secondary,
        plus_action,
        Some(plus_focus),
        true,
    );
}

fn draw_segment_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &ScheduleSegmentRowLayout,
    label: &str,
    labels: &[&str],
    selected: usize,
    hovered: Option<usize>,
    focus_ids: &[FocusId],
    motion_key: &'static str,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let control = screen_rect(context.viewport, row.control, context.scroll_offset);
    let selected = selected.min(labels.len().saturating_sub(1));
    let pill = context
        .motion
        .control_spring(motion_key, selected as f32, context.now_ms);
    canvas.segmented(control, labels, selected, Some(pill), hovered);
    if context.focused.is_some_and(|id| focus_ids.contains(&id)) {
        canvas.focus_ring(control, RADIUS_CONTROL);
    }
}

fn draw_editor_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &ScheduleLayout,
    total: usize,
    selected_index: Option<usize>,
    selected: Option<&CleanupSchedule>,
) {
    let card = screen_rect(
        context.viewport,
        measured.editor_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.editor_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Sliders, title, "Schedule editor");
    let subtitle = screen_rect(
        context.viewport,
        measured.editor_subtitle,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, subtitle, EDITOR_SUBTITLE, 3);
    let disclosure = screen_rect(
        context.viewport,
        measured.schedule_disclosure,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, disclosure, SCHEDULE_DISCLOSURE, 3);

    let can_switch = total > 1;
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(
            context.viewport,
            measured.schedule_prev,
            context.scroll_offset,
        ),
        Icon::ChevronLeft,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SelectSchedule(-1)),
        Some(SCHEDULE_PREV_FOCUS),
        can_switch,
    );
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(
            context.viewport,
            measured.schedule_next,
            context.scroll_offset,
        ),
        Icon::ChevronRight,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SelectSchedule(1)),
        Some(SCHEDULE_NEXT_FOCUS),
        can_switch,
    );
    let position_bounds = screen_rect(
        context.viewport,
        measured.schedule_position,
        context.scroll_offset,
    );
    let position = schedule_position_text(selected_index, total);
    canvas.text_small(
        &charts::fit_text(&position, width(position_bounds), TYPE_SMALL),
        position_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.schedule_add,
        Icon::Plus,
        "Add schedule",
        ButtonKind::Primary,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.schedule_remove,
        Icon::Trash,
        "Remove schedule",
        ButtonKind::Danger,
        Action::Command(PageCommand::RemoveSelectedSchedule),
        Some(SCHEDULE_REMOVE_FOCUS),
        selected.is_some(),
    );
    if let Some(message) = measured.schedule_message {
        draw_message(
            canvas,
            screen_rect(context.viewport, message, context.scroll_offset),
            EDITOR_EMPTY_MESSAGE,
            false,
        );
    }
    let Some(schedule) = selected else {
        return;
    };

    if let Some(row) = &measured.schedule_enabled_row {
        let detail = schedule_trigger_summary(schedule.trigger, schedule.cooldown_minutes);
        draw_toggle_row(
            canvas,
            context,
            row,
            "Enabled",
            &detail,
            schedule.enabled,
            Action::Command(PageCommand::ToggleSelectedSchedule),
            SCHEDULE_ENABLED_FOCUS,
            true,
        );
    }

    if let (Some(label_bounds), Some(field_bounds)) =
        (measured.schedule_name_label, measured.schedule_name_field)
    {
        let label = screen_rect(context.viewport, label_bounds, context.scroll_offset);
        canvas.text_small("Schedule name", label, brush_ref(&canvas.brushes.muted));
        let field = screen_rect(context.viewport, field_bounds, context.scroll_offset);
        let editing = context.shell.schedule_name_editing();
        let draft = context.shell.schedule_name_draft();
        let empty = draft.as_deref().unwrap_or(&schedule.name).trim().is_empty();
        let mut shown = draft.unwrap_or_else(|| schedule.name.clone());
        if editing {
            let caret = context.shell.schedule_name_caret().min(shown.len());
            let caret = if shown.is_char_boundary(caret) {
                caret
            } else {
                shown.len()
            };
            shown.insert(caret, '|');
        }
        if shown.is_empty() {
            shown = "Name this schedule".to_string();
        }
        canvas.fill_round(field, RADIUS_CONTROL, brush_ref(&canvas.brushes.card_alt));
        let border = if editing {
            brush_ref(&canvas.brushes.accent)
        } else if context.hover == Some(Action::Command(PageCommand::BeginScheduleNameEdit)) {
            brush_ref(&canvas.brushes.border_strong)
        } else {
            brush_ref(&canvas.brushes.border)
        };
        canvas.stroke_round(
            field,
            RADIUS_CONTROL,
            border,
            if editing { 2.0 } else { 1.0 },
        );
        let text_bounds = rect(
            field.left + SPACE_3,
            field.top + SPACE_2,
            (field.right - SPACE_3).max(field.left),
            (field.bottom - SPACE_2).max(field.top),
        );
        canvas.text_small(
            &charts::fit_text(&shown, width(text_bounds), TYPE_SMALL),
            text_bounds,
            brush_ref(if empty && !editing {
                &canvas.brushes.muted
            } else {
                &canvas.brushes.ink
            }),
        );
        if context.focused == Some(SCHEDULE_NAME_FOCUS) {
            canvas.focus_ring(field, RADIUS_CONTROL);
        }
    }

    if let Some(validation_bounds) = measured.schedule_validation {
        let bounds = screen_rect(context.viewport, validation_bounds, context.scroll_offset);
        let draft = context.shell.schedule_name_draft();
        match schedule_validation_message(schedule, draft.as_deref()) {
            Some(message) => {
                let text = format!("Not ready: {message}");
                canvas.text_caption(
                    &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                    bounds,
                    brush_ref(&canvas.brushes.amber),
                );
            }
            None => {
                canvas.text_caption(
                    &charts::fit_text(
                        "Schedule is valid and ready when enabled.",
                        width(bounds),
                        TYPE_CAPTION,
                    ),
                    bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }

    if let Some(row) = &measured.schedule_trigger_row {
        let hovered = (0..SCHEDULE_TRIGGER_LABELS.len()).find(|index| {
            context.hover
                == Some(Action::Command(PageCommand::SetScheduleTriggerKind(
                    *index == 0,
                )))
        });
        draw_segment_row(
            canvas,
            context,
            row,
            "Trigger type",
            &SCHEDULE_TRIGGER_LABELS,
            schedule_trigger_index(schedule.trigger),
            hovered,
            &SCHEDULE_TRIGGER_FOCUS,
            "page-schedule-trigger",
        );
    }

    if let Some(row) = &measured.schedule_time_row {
        let hovered = (0..SCHEDULE_TIME_LABELS.len()).find(|index| {
            context.hover
                == Some(Action::Command(PageCommand::SetSelectedScheduleTrigger(
                    *index as u8,
                )))
        });
        draw_segment_row(
            canvas,
            context,
            row,
            "Time trigger",
            &SCHEDULE_TIME_LABELS,
            schedule_time_index(schedule.trigger),
            hovered,
            &SCHEDULE_TIME_FOCUS,
            "page-schedule-time",
        );
    }

    if let Some(row) = &measured.schedule_value_row {
        let (label, value) = match schedule.trigger {
            ScheduleTrigger::Interval { minutes } => ("Run every", format!("{minutes} min")),
            ScheduleTrigger::LowMemory { threshold_percent } => {
                ("Memory threshold", format!("{threshold_percent:.0}%"))
            }
            ScheduleTrigger::SignIn => ("Trigger value", "Not needed".to_string()),
        };
        draw_adjust_row(
            canvas,
            context,
            row,
            label,
            &value,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            SCHEDULE_VALUE_MINUS_FOCUS,
            SCHEDULE_VALUE_PLUS_FOCUS,
        );
    }

    if let Some(help_bounds) = measured.schedule_help {
        let bounds = screen_rect(context.viewport, help_bounds, context.scroll_offset);
        canvas.text_caption(
            &charts::fit_text(
                &schedule_trigger_help(schedule.trigger),
                width(bounds),
                TYPE_CAPTION,
            ),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }

    if let Some(row) = &measured.schedule_cooldown_row {
        draw_adjust_row(
            canvas,
            context,
            row,
            "Cooldown",
            &format!("{} min", schedule.cooldown_minutes),
            Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
            Action::Command(PageCommand::AdjustScheduleCooldown(5)),
            SCHEDULE_COOLDOWN_MINUS_FOCUS,
            SCHEDULE_COOLDOWN_PLUS_FOCUS,
        );
    }

    if let Some(label) = measured.schedule_operations_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_small("Operations", bounds, brush_ref(&canvas.brushes.ink));
    }
    for (index, row) in measured.schedule_operation_rows.iter().enumerate() {
        let Some(operation) = MemoryOperation::ALL.get(index).copied() else {
            continue;
        };
        let included = schedule.operations.contains(&operation);
        let label = MemoryOperationCatalog::get_info(operation).display_name;
        draw_toggle_row(
            canvas,
            context,
            row,
            label,
            if included {
                "Included in this schedule."
            } else {
                "Not included."
            },
            included,
            Action::Command(PageCommand::ToggleScheduleOperation(index)),
            SCHEDULE_OP_FOCUS[index],
            true,
        );
    }

    if let Some(label) = measured.schedule_protected_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_small(
            "Protected processes for this schedule",
            bounds,
            brush_ref(&canvas.brushes.ink),
        );
    }
    for (index, row) in measured.schedule_protected_rows.iter().enumerate() {
        let Some(candidate) = PROTECTED_PROCESS_CANDIDATES.get(index).copied() else {
            continue;
        };
        let protected = schedule
            .protected_process_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(candidate));
        let label = format!("Protect {candidate}");
        draw_toggle_row(
            canvas,
            context,
            row,
            &label,
            "Skipped by this schedule.",
            protected,
            Action::Command(PageCommand::ToggleScheduleProtected(index)),
            SCHEDULE_PROTECTED_FOCUS[index],
            true,
        );
    }
}

fn schedule_hit_regions(context: &PageContext<'_>, measured: &ScheduleLayout) -> Vec<HitRegion> {
    let mut hits = Vec::new();
    if width(measured.calendar_prev) > 0.0 {
        command_hit(
            &mut hits,
            context,
            measured.calendar_prev,
            Action::Command(PageCommand::PreviousScheduleMonth),
            Some(SCHEDULE_CALENDAR_PREV_FOCUS),
            true,
        );
        command_hit(
            &mut hits,
            context,
            measured.calendar_next,
            Action::Command(PageCommand::NextScheduleMonth),
            Some(SCHEDULE_CALENDAR_NEXT_FOCUS),
            true,
        );
        command_hit(
            &mut hits,
            context,
            measured.calendar_today,
            Action::Command(PageCommand::ScheduleToday),
            Some(SCHEDULE_CALENDAR_TODAY_FOCUS),
            true,
        );
        for cell in &measured.calendar_cells {
            let Some(date) = cell.date else {
                continue;
            };
            add_hit(
                &mut hits,
                context,
                cell.bounds,
                Action::Command(PageCommand::SelectScheduleDate {
                    year: date.year,
                    month: date.month,
                    day: date.day,
                }),
                None,
            );
        }
    }
    let total = context.shell.current_settings().schedules.len();
    let selected = context.shell.selected_schedule();
    let can_switch = total > 1;
    command_hit(
        &mut hits,
        context,
        measured.schedule_prev,
        Action::Command(PageCommand::SelectSchedule(-1)),
        Some(SCHEDULE_PREV_FOCUS),
        can_switch,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_next,
        Action::Command(PageCommand::SelectSchedule(1)),
        Some(SCHEDULE_NEXT_FOCUS),
        can_switch,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_add,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_remove,
        Action::Command(PageCommand::RemoveSelectedSchedule),
        Some(SCHEDULE_REMOVE_FOCUS),
        selected.is_some(),
    );
    if selected.is_none() {
        return hits;
    }
    if let Some(row) = &measured.schedule_enabled_row {
        command_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleSelectedSchedule),
            Some(SCHEDULE_ENABLED_FOCUS),
            true,
        );
    }
    if let Some(field) = measured.schedule_name_field {
        add_hit(
            &mut hits,
            context,
            field,
            Action::Command(PageCommand::BeginScheduleNameEdit),
            Some(SCHEDULE_NAME_FOCUS),
        );
    }
    if let Some(row) = &measured.schedule_trigger_row {
        let control_screen = screen_rect(context.viewport, row.control, context.scroll_offset);
        for (index, focus) in SCHEDULE_TRIGGER_FOCUS.iter().enumerate() {
            if let Some(segment) = segment_rect(control_screen, index, SCHEDULE_TRIGGER_FOCUS.len())
            {
                if let Some(bounds) = clip_rect(segment, context.viewport) {
                    hits.push(HitRegion {
                        bounds,
                        action: Action::Command(PageCommand::SetScheduleTriggerKind(index == 0)),
                        focus: Some(*focus),
                    });
                }
            }
        }
    }
    if let Some(row) = &measured.schedule_time_row {
        let control_screen = screen_rect(context.viewport, row.control, context.scroll_offset);
        for (index, focus) in SCHEDULE_TIME_FOCUS.iter().enumerate() {
            if let Some(segment) = segment_rect(control_screen, index, SCHEDULE_TIME_FOCUS.len()) {
                if let Some(bounds) = clip_rect(segment, context.viewport) {
                    hits.push(HitRegion {
                        bounds,
                        action: Action::Command(PageCommand::SetSelectedScheduleTrigger(
                            index as u8,
                        )),
                        focus: Some(*focus),
                    });
                }
            }
        }
    }
    if let Some(row) = &measured.schedule_value_row {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            Some(SCHEDULE_VALUE_MINUS_FOCUS),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            Some(SCHEDULE_VALUE_PLUS_FOCUS),
        );
    }
    if let Some(row) = &measured.schedule_cooldown_row {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
            Some(SCHEDULE_COOLDOWN_MINUS_FOCUS),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustScheduleCooldown(5)),
            Some(SCHEDULE_COOLDOWN_PLUS_FOCUS),
        );
    }
    for (index, row) in measured.schedule_operation_rows.iter().enumerate() {
        add_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleScheduleOperation(index)),
            Some(SCHEDULE_OP_FOCUS[index]),
        );
    }
    for (index, row) in measured.schedule_protected_rows.iter().enumerate() {
        add_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleScheduleProtected(index)),
            Some(SCHEDULE_PROTECTED_FOCUS[index]),
        );
    }
    hits
}

/// Interactive regions returned by the Schedule page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    schedule_hit_regions(context, &measured)
}

/// Paints the Schedule page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    let settings = context.shell.current_settings();
    let schedules = settings.schedules;
    let activity = context.shell.activity_records();
    let now_unix_ms = current_unix_ms();
    let calendar = context.shell.schedule_calendar();
    let upcoming = upcoming_entries(&schedules, now_unix_ms);
    let total = schedules.len();
    let selected_index = context
        .shell
        .selected_schedule_index()
        .filter(|index| *index < total);
    let selected = selected_index.and_then(|index| schedules.get(index));

    draw_page_heading(canvas, context);
    with_card_entrance(
        canvas,
        context,
        0,
        measured.calendar_card,
        |canvas, context| {
            draw_calendar_card(
                canvas,
                context,
                &measured,
                calendar.as_ref(),
                &activity,
                &schedules,
                now_unix_ms,
            );
        },
    );
    with_card_entrance(
        canvas,
        context,
        1,
        measured.selected_card,
        |canvas, context| {
            draw_selected_card(canvas, context, &measured, calendar.as_ref(), &activity);
        },
    );
    with_card_entrance(
        canvas,
        context,
        2,
        measured.upcoming_card,
        |canvas, context| {
            draw_upcoming_card(canvas, context, &measured, &upcoming);
        },
    );
    with_card_entrance(
        canvas,
        context,
        3,
        measured.editor_card,
        |canvas, context| {
            draw_editor_card(canvas, context, &measured, total, selected_index, selected);
        },
    );
    let hits = schedule_hit_regions(context, &measured);
    PageOutput {
        content_height: measured.content_height,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_store::ActivitySource;

    fn interval(minutes: u32) -> ScheduleTrigger {
        ScheduleTrigger::Interval { minutes }
    }

    fn schedule(name: &str, trigger: ScheduleTrigger, enabled: bool) -> CleanupSchedule {
        let mut schedule = CleanupSchedule::new(
            "schedule-id",
            name,
            trigger,
            vec![MemoryOperation::LowPriorityStandbyList],
        );
        schedule.enabled = enabled;
        schedule
    }

    fn record(finished_at_ms: u64, succeeded: usize, failed: usize) -> ActivityRecord {
        ActivityRecord {
            started_at_ms: finished_at_ms.saturating_sub(1_500),
            finished_at_ms,
            elapsed_ms: 1_500,
            available_before_bytes: 1_000,
            available_after_bytes: 2_000,
            succeeded_count: succeeded,
            failed_count: failed,
            source: ActivitySource::Manual,
            rows: Vec::new(),
        }
    }

    fn date(year: i32, month: u32, day: u32) -> ScheduleDate {
        ScheduleDate::new(year, month, day).expect("valid test date")
    }

    #[test]
    fn calendar_math_matches_leap_years_and_known_weekdays() {
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2100));
        assert!(is_leap_year(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(days_in_month(2026, 13), 0);

        let dec20 = date(2026, 12, 20);
        assert_eq!(weekday_index(dec20), 6);
        assert_eq!(format_date(dec20), "2026-12-20");
        assert_eq!(format_long_date(dec20), "Sunday, 20 December 2026");
        assert_eq!(format_month(dec20.month()), "December 2026");
        assert_eq!(add_calendar_days(dec20, 12), date(2027, 1, 1));

        let days = calendar_days(dec20.month());
        assert_eq!(days.len(), 42);
        assert_eq!(days[0], None);
        assert_eq!(days[1], Some(date(2026, 12, 1)));
        assert_eq!(days[31], Some(date(2026, 12, 31)));
        assert!(days[32..].iter().all(Option::is_none));

        assert_eq!(
            month_shift(dec20.month(), 1),
            ScheduleMonth {
                year: 2027,
                month: 1
            }
        );
        assert_eq!(
            month_shift(
                ScheduleMonth {
                    year: 2027,
                    month: 1
                },
                -13
            ),
            ScheduleMonth {
                year: 2025,
                month: 12
            }
        );
        assert_eq!(ScheduleDate::new(2026, 2, 29), None);
        assert_eq!(ScheduleMonth::new(2026, 0), None);
    }

    #[test]
    fn calendar_state_navigation_clamps_month_days_and_backtracks() {
        let mut state = CalendarState::new(date(2026, 1, 31));
        state.navigate_month(1);
        assert_eq!(
            state.visible_month,
            ScheduleMonth {
                year: 2026,
                month: 2
            }
        );
        assert_eq!(state.selected_date, date(2026, 2, 28));
        state.navigate_day(-28);
        assert_eq!(state.selected_date, date(2026, 1, 31));
        assert_eq!(state.visible_month, date(2026, 1, 31).month());
        state.navigate_day(29);
        assert_eq!(state.selected_date, date(2026, 3, 1));
        state.select_date(date(2025, 12, 5));
        assert_eq!(state.visible_month, date(2025, 12, 5).month());
        state.go_to_today();
        assert_eq!(state.selected_date, state.today);
        assert_eq!(state.visible_month, state.today.month());

        assert_eq!(
            parse_local_date_prefix("2026-12-20 23:59:59"),
            Some(date(2026, 12, 20))
        );
        assert_eq!(parse_local_date_prefix("not a date"), None);
    }

    #[test]
    fn interval_slot_projection_uses_last_run_and_larger_gap() {
        let now = 10_000_000;
        let mut item = schedule("Interval", interval(60), true);
        assert_eq!(next_interval_slot_ms(&item, now), Some(now));

        let last = 1_000_000;
        item.last_run_ms = Some(last);
        assert_eq!(
            next_interval_slot_ms(&item, last + 1_000),
            Some(last + 3_600_000)
        );
        item.cooldown_minutes = 120;
        assert_eq!(
            next_interval_slot_ms(&item, last + 1_000),
            Some(last + 7_200_000)
        );
        assert_eq!(
            next_interval_slot_ms(&item, last + 7_200_001),
            Some(last + 7_200_001)
        );

        item.enabled = false;
        assert_eq!(next_interval_slot_ms(&item, now), None);
        item.enabled = true;
        item.trigger = ScheduleTrigger::SignIn;
        assert_eq!(next_interval_slot_ms(&item, now), None);
        let mut invalid = schedule("Invalid", interval(60), true);
        invalid.operations.clear();
        assert_eq!(next_interval_slot_ms(&invalid, now), None);
    }

    #[test]
    fn day_summary_counts_activity_statuses_and_projected_slots() {
        let now_ms = current_unix_ms();
        let Some(today) = local_date_for_unix_ms(now_ms) else {
            return;
        };
        let activity = vec![
            record(now_ms, 2, 0),
            record(now_ms, 1, 1),
            record(now_ms, 0, 1),
            record(now_ms, 0, 0),
        ];
        let schedules = vec![schedule("Interval", interval(60), true)];
        let summary = calendar_day_summary(today, &activity, &schedules, now_ms);
        assert_eq!(summary.recorded_runs, 4);
        assert_eq!(summary.success_runs, 1);
        assert_eq!(summary.partial_runs, 1);
        assert_eq!(summary.failed_runs, 1);
        assert_eq!(summary.neutral_runs, 1);
        assert_eq!(summary.projected_slots, 1);
    }

    #[test]
    fn upcoming_entries_include_only_enabled_schedules_and_mark_invalid() {
        let now = 1_000_000;
        let mut projected = schedule("Projected", interval(60), true);
        projected.last_run_ms = Some(now - 10 * 60_000);
        let due = schedule("Due", interval(60), true);
        let disabled = schedule("Disabled", interval(60), false);
        let mut invalid = schedule("Broken", interval(60), true);
        invalid.operations.clear();
        let entries = upcoming_entries(&[projected.clone(), due, disabled, invalid], now);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].schedule_index, 0);
        assert_eq!(entries[0].name, "Projected");
        assert_eq!(entries[0].status, "Projected");
        assert_eq!(entries[0].tone, ChipTone::Accent);
        let slot = next_interval_slot_ms(&projected, now).expect("projected slot");
        assert_eq!(
            entries[0].when,
            format!("Next projected: {}", crate::clock::local_timestamp_ms(slot))
        );
        assert_eq!(entries[1].schedule_index, 1);
        assert_eq!(entries[1].status, "Due now");
        assert_eq!(entries[1].tone, ChipTone::Warning);
        assert_eq!(entries[2].schedule_index, 3);
        assert_eq!(entries[2].status, "Not ready");
        assert_eq!(entries[2].tone, ChipTone::Danger);
        assert!(entries[2].when.contains("Select at least one operation"));
        assert!(entries.iter().all(|entry| entry.name != "Disabled"));
    }

    #[test]
    fn schedule_validation_messages_cover_name_operations_and_values() {
        let mut item = schedule("", ScheduleTrigger::SignIn, false);
        assert_eq!(
            schedule_validation_message(&item, None).as_deref(),
            Some("A cleanup schedule needs a name.")
        );
        assert_eq!(schedule_validation_message(&item, Some("Nightly")), None);

        item.operations.clear();
        assert_eq!(
            schedule_validation_message(&item, Some("Nightly")).as_deref(),
            Some("Select at least one operation for the schedule.")
        );

        item.operations
            .push(MemoryOperation::LowPriorityStandbyList);
        item.trigger = interval(0);
        assert_eq!(
            schedule_validation_message(&item, Some("Nightly")).as_deref(),
            Some("The interval must be at least one minute.")
        );
        item.trigger = ScheduleTrigger::LowMemory {
            threshold_percent: 0.0,
        };
        assert_eq!(
            schedule_validation_message(&item, Some("Nightly")).as_deref(),
            Some("The memory threshold must be between 0 and 100 percent.")
        );
        assert_eq!(schedule_position_text(None, 0), "No schedules yet");
        assert_eq!(schedule_position_text(Some(0), 3), "Schedule 1 of 3");
        assert_eq!(schedule_position_text(Some(2), 3), "Schedule 3 of 3");
    }

    #[test]
    fn layout_fits_calendar_and_editor_at_narrow_and_wide_widths() {
        let calendar = CalendarState::new(date(2026, 12, 20));
        for width_value in [426.0_f32, 720.0_f32] {
            let layout = layout_for(
                width_value,
                Some(&calendar),
                3,
                2,
                true,
                true,
                Some(interval(60)),
            );
            assert_eq!(layout.calendar_cells.len(), 42);
            assert!(layout.calendar_card.right <= width_value + 0.001);
            assert!(layout.calendar_card.bottom < layout.selected_card.top);
            assert!(layout.selected_card.bottom < layout.upcoming_card.top);
            assert!(layout.upcoming_card.bottom < layout.editor_card.top);
            assert!(layout.content_height > layout.editor_card.bottom);

            assert_eq!(layout.selected_rows.len(), 3);
            assert!(layout.selected_note.is_some());
            assert_eq!(layout.upcoming_rows.len(), 2);
            assert!(layout.schedule_message.is_none());
            assert!(layout.schedule_enabled_row.is_some());
            assert!(layout.schedule_name_field.is_some());
            assert!(layout.schedule_validation.is_some());
            assert!(layout.schedule_trigger_row.is_some());
            assert!(layout.schedule_time_row.is_some());
            assert!(layout.schedule_value_row.is_some());
            assert!(layout.schedule_help.is_some());
            assert!(layout.schedule_cooldown_row.is_some());
            assert!(layout.schedule_operations_label.is_some());
            assert!(layout.schedule_protected_label.is_some());

            let inner_left = 16.0;
            let inner_right = width_value - 16.0;
            for cell in &layout.calendar_cells {
                assert!(cell.bounds.left >= inner_left - 0.001);
                assert!(cell.bounds.right <= inner_right + 0.001);
                assert!(cell.bounds.top >= layout.calendar_weekday_headers[0].bottom);
                assert!(cell.bounds.bottom <= layout.calendar_legend.top + 0.001);
            }
            assert!(layout.calendar_legend.bottom <= layout.calendar_note.unwrap().top);
            assert!(layout.calendar_note.unwrap().bottom < layout.calendar_card.bottom);
            for row in layout
                .selected_rows
                .iter()
                .chain(layout.upcoming_rows.iter())
            {
                assert!(row.left >= inner_left - 0.001);
                assert!(row.right <= inner_right + 0.001);
            }
            assert!(layout.schedule_prev.right <= layout.schedule_position.left);
            assert!(layout.schedule_position.right <= layout.schedule_next.left);
            assert!(layout.schedule_add.right <= layout.schedule_remove.left);
            for row in &layout.schedule_operation_rows {
                assert!(row.row.left >= inner_left - 0.001);
                assert!(row.row.right <= inner_right + 0.001);
                assert!(row.row.bottom <= layout.editor_card.bottom);
            }
            for row in &layout.schedule_protected_rows {
                assert!(row.row.left >= inner_left - 0.001);
                assert!(row.row.right <= inner_right + 0.001);
                assert!(row.row.bottom <= layout.editor_card.bottom);
            }
            let columns = if width_value >= 720.0 { 2 } else { 1 };
            assert_eq!(
                layout.schedule_operation_rows[1].row.top,
                if columns == 2 {
                    layout.schedule_operation_rows[0].row.top
                } else {
                    layout.schedule_operation_rows[0].row.bottom
                }
            );
            if columns == 2 {
                assert!(
                    layout.schedule_operation_rows[1].row.left
                        > layout.schedule_operation_rows[0].row.left
                );
                assert_eq!(
                    layout.schedule_operation_rows[0].row.top,
                    layout.schedule_operation_rows[1].row.top
                );
                assert_eq!(
                    layout.schedule_operation_rows[2].row.top,
                    layout.schedule_operation_rows[3].row.top
                );
                assert!(
                    layout.schedule_operation_rows[2].row.top
                        > layout.schedule_operation_rows[0].row.top
                );
            } else {
                assert_eq!(
                    layout.schedule_operation_rows[1].row.left,
                    layout.schedule_operation_rows[0].row.left
                );
                assert!(
                    layout.schedule_operation_rows[1].row.top
                        > layout.schedule_operation_rows[0].row.top
                );
            }
        }
    }

    #[test]
    fn layout_and_copy_have_honest_empty_states() {
        let layout = layout_for(426.0, None, 0, 0, false, false, None);
        assert!(layout.calendar_message.is_some());
        assert!(layout.calendar_cells.is_empty());
        assert!(layout.calendar_note.is_none());
        assert!(layout.selected_rows.is_empty());
        assert!(layout.selected_message.is_some());
        assert!(layout.upcoming_rows.is_empty());
        assert!(layout.upcoming_message.is_some());
        assert!(layout.schedule_message.is_some());
        assert!(layout.schedule_enabled_row.is_none());
        assert!(layout.schedule_operation_rows[0].row.top > layout.schedule_add.bottom);
        assert!(layout.content_height > layout.editor_card.bottom);
        assert!(CALENDAR_UNAVAILABLE_MESSAGE.contains("local date is unavailable"));
        assert!(SELECTED_EMPTY_MESSAGE.contains("No runs recorded"));
        assert!(UPCOMING_EMPTY_MESSAGE.contains("No upcoming runs"));
        assert!(EDITOR_EMPTY_MESSAGE.contains("Add a schedule"));
        assert!(SCHEDULE_DISCLOSURE.contains("only while the cleaner is running"));
    }
}
