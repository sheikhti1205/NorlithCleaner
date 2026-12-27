//! Schedule page: calendar of recorded runs, selected-day history, upcoming
//! schedule eligibility and the compact saved-schedule list. Add and Edit open
//! a modal draft popup owned by the page layout and host overlay.
//!
//! The Schedule page owns its own calendar state through the shell: month
//! browsing, Today and day selection are wired to `PageCommand` variants and
//! persisted in session UI state so the selected day's runs update live.

use std::time::SystemTime;

use norlith_core::motion::Easing;
use norlith_core::operations::{MemoryOperation, MemoryOperationCatalog};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD;

use crate::activity_store::ActivityRecord;
use crate::state::{PageCommand, ScheduleDraft, PROTECTED_PROCESS_CANDIDATES};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::motion;
use crate::ui::tokens::{
    mix_color, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4,
    SPACE_5, TYPE_BODY, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, button_colors, contains, height, inset, rect, segment_rect, width, ButtonKind,
    ButtonVisual, Canvas, ChipTone,
};

use super::{
    add_hit, button_visual, command_hit, draw_bar_row, draw_card_title, draw_command_button_icon,
    draw_message, draw_page_heading, page_header_layout, paint_icon_button_feedback, screen_rect,
    with_card_entrance, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const CALENDAR_ROW_COUNT: usize = 6;
const CALENDAR_COLUMN_COUNT: usize = 7;
const CALENDAR_CELL_HEIGHT: f32 = 40.0;
const CALENDAR_CELL_GAP: f32 = 4.0;
const CALENDAR_DOT_RADIUS: f32 = 2.4;
const CALENDAR_DOT_SPACING: f32 = 8.0;
const CALENDAR_MAX_DOTS: usize = 5;
const CAPTION_LINE_HEIGHT: f32 = 16.0;
const SELECTED_ROW_HEIGHT: f32 = 46.0;
const SELECTED_MESSAGE_HEIGHT: f32 = 48.0;
const UPCOMING_ROW_HEIGHT: f32 = 62.0;
const UPCOMING_MESSAGE_HEIGHT: f32 = 46.0;
const SCHEDULE_ROW_HEIGHT: f32 = 48.0;
const SCHEDULE_ROW_BUTTON_SIZE: f32 = 26.0;
const SCHEDULE_LIST_ADD_HEIGHT: f32 = 30.0;
const NOTE_HEIGHT: f32 = 36.0;
const EDITOR_EMPTY_MESSAGE_HEIGHT: f32 = 32.0;

const POPUP_MAX_WIDTH: f32 = 700.0;
const POPUP_TITLE_HEIGHT: f32 = 26.0;
const POPUP_LABEL_HEIGHT: f32 = 18.0;
const POPUP_HELPER_HEIGHT: f32 = 16.0;
const POPUP_SAVE_WIDTH: f32 = 112.0;
const POPUP_DISCARD_WIDTH: f32 = 112.0;
const POPUP_FOOTER_NOTE_WIDTH: f32 = 64.0;
const POPUP_FOOTER_NOTE_HEIGHT: f32 = 16.0;
const POPUP_DISCLOSURE_GAP: f32 = SPACE_1;
const POPUP_HELP_MAX_LINES: usize = 3;
const POPUP_SEGMENT_WRAP_WIDTH: f32 = 224.0;
const POPUP_ADJUST_INLINE_MIN_WIDTH: f32 = 244.0;
const POPUP_LIST_SUBCOLUMN_MIN_WIDTH: f32 = 200.0;
const POPUP_BUTTON_ICON: f32 = 16.0;
const POPUP_BUTTON_ICON_GAP: f32 = 8.0;
const POPUP_BUTTON_TEXT_FACTOR: f32 = 0.56;
const POPUP_BUTTON_LABEL_SLACK: f32 = 4.0;
const POPUP_BUTTON_SIDE_PADDING: f32 = 10.0;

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
    "Dots: recorded runs (ok, partial, failed; up to five). Ring: projected slot.";
const CALENDAR_NAVIGATION_NOTE: &str =
    "Browse months with the arrows; click a date to see its runs.";
const CALENDAR_UNAVAILABLE_MESSAGE: &str =
    "The local date is unavailable, so the calendar cannot be shown.";
const SCHEDULE_DISCLOSURE: &str =
    "In-app interval and low-memory monitoring runs only while the cleaner is running.";
const SELECTED_SUBTITLE_FALLBACK: &str =
    "Recorded runs are read from local Activity for the selected day only.";
const SELECTED_SUBTITLE_SUFFIX: &str = "recorded runs from local Activity.";
const SELECTED_EMPTY_MESSAGE: &str =
    "No runs recorded on the selected day. Calendar dots and this list come only from Activity.";
const SELECTED_UNAVAILABLE_MESSAGE: &str =
    "The local date is unavailable; recorded runs cannot be grouped by day.";
const UPCOMING_SUBTITLE: &str =
    "Next eligibility per enabled schedule. Interval times are projections while the app runs.";
const UPCOMING_EMPTY_MESSAGE: &str =
    "No upcoming runs. Add a schedule or enable a valid one to see next eligibility.";
const EDITOR_EMPTY_MESSAGE: &str =
    "Add a schedule to choose operations, trigger, cooldown and protection.";
const SCHEDULE_TRIGGER_LABELS: [&str; 2] = ["Memory level", "Time-based"];
const SCHEDULE_TIME_LABELS: [&str; 2] = ["At sign-in", "Every interval"];

const SCHEDULE_CALENDAR_PREV_FOCUS: FocusId = FocusId::new("page-schedule-calendar-prev");
const SCHEDULE_CALENDAR_NEXT_FOCUS: FocusId = FocusId::new("page-schedule-calendar-next");
const SCHEDULE_CALENDAR_TODAY_FOCUS: FocusId = FocusId::new("page-schedule-calendar-today");
const SCHEDULE_ADD_FOCUS: FocusId = FocusId::new("page-schedule-add");
const SCHEDULE_ENABLED_FOCUS: FocusId = FocusId::new("page-schedule-enabled");
/// Focus id of the schedule name field shared by the popup and name editor.
pub const SCHEDULE_NAME_FOCUS: FocusId = FocusId::new("page-schedule-name");
/// Popup Save/Add primary button focus.
pub const SCHEDULE_SAVE_FOCUS: FocusId = FocusId::new("page-schedule-popup-save");
/// Popup Discard secondary button focus.
pub const SCHEDULE_DISCARD_FOCUS: FocusId = FocusId::new("page-schedule-popup-discard");
/// Popup close X button focus.
pub const SCHEDULE_POPUP_CLOSE_FOCUS: FocusId = FocusId::new("page-schedule-popup-close");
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

/// One saved schedule row in the compact Schedules card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleListRowLayout {
    pub row: D2D_RECT_F,
    pub name: D2D_RECT_F,
    pub detail: D2D_RECT_F,
    pub edit: D2D_RECT_F,
    pub remove: D2D_RECT_F,
}

/// One clickable popup control with its action and focus target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupControl {
    pub bounds: D2D_RECT_F,
    pub action: Action,
    pub focus: FocusId,
    pub label: &'static str,
}

/// What a pointer landed on while the Add/Edit schedule popup is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedulePopupHit {
    Control { action: Action, focus: FocusId },
    Card,
    Backdrop,
}

/// Measured geometry of the modal Add/Edit schedule draft popup in client DIPs.
#[derive(Clone, Debug, PartialEq)]
pub struct SchedulePopupLayout {
    pub bounds: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub draft_chip: Option<D2D_RECT_F>,
    pub subtitle: D2D_RECT_F,
    pub close: D2D_RECT_F,
    pub enabled_row: ScheduleToggleRowLayout,
    pub name_label: D2D_RECT_F,
    pub name_field: D2D_RECT_F,
    pub validation: D2D_RECT_F,
    pub trigger_row: ScheduleSegmentRowLayout,
    pub time_row: Option<ScheduleSegmentRowLayout>,
    pub value_row: Option<ScheduleAdjustRowLayout>,
    pub help: D2D_RECT_F,
    pub cooldown_row: ScheduleAdjustRowLayout,
    pub operations_label: D2D_RECT_F,
    pub operation_rows: [ScheduleToggleRowLayout; 8],
    pub protected_label: D2D_RECT_F,
    pub protected_rows: [ScheduleToggleRowLayout; 3],
    pub disclosure: Option<D2D_RECT_F>,
    pub footer_note: D2D_RECT_F,
    pub discard: D2D_RECT_F,
    pub save: D2D_RECT_F,
    pub content_bottom: f32,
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
    pub schedules_card: D2D_RECT_F,
    pub schedules_title: D2D_RECT_F,
    pub schedules_subtitle: D2D_RECT_F,
    pub schedules_add: D2D_RECT_F,
    pub schedules_message: Option<D2D_RECT_F>,
    pub schedule_rows: Vec<ScheduleListRowLayout>,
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

/// Centres of the recorded-run dots inside one calendar day cell.
///
/// The dot count shrinks when a narrow cell cannot hold five dots at the
/// minimum separation, and every dot stays inside `bounds`.
fn calendar_dot_centers(bounds: D2D_RECT_F, count: usize) -> Vec<(f32, f32)> {
    let diameter = CALENDAR_DOT_RADIUS * 2.0;
    let margin = 1.0;
    if width(bounds) <= diameter + margin * 2.0 || height(bounds) < diameter + margin * 2.0 {
        return Vec::new();
    }
    let available_width = (width(bounds) - margin * 2.0).max(0.0);
    let max_fit = (available_width / (diameter + 0.5)).floor() as usize;
    let count = count.min(CALENDAR_MAX_DOTS).min(max_fit);
    if count == 0 {
        return Vec::new();
    }
    let usable = (width(bounds) - margin * 2.0 - diameter).max(0.0);
    let spacing = if count > 1 {
        CALENDAR_DOT_SPACING
            .min(usable / (count - 1) as f32)
            .max(0.0)
    } else {
        0.0
    };
    let span = spacing * (count.saturating_sub(1)) as f32;
    let start = bounds.left + (width(bounds) - span) * 0.5;
    let min_cy = bounds.top + CALENDAR_DOT_RADIUS;
    let max_cy = (bounds.bottom - CALENDAR_DOT_RADIUS).max(min_cy);
    let cy = (bounds.bottom - 11.0).clamp(min_cy, max_cy);
    (0..count)
        .map(|index| (start + spacing * index as f32, cy))
        .collect()
}

fn run_duration_fraction(elapsed_ms: u64, max_elapsed_ms: u64) -> f32 {
    if max_elapsed_ms == 0 {
        0.0
    } else {
        (elapsed_ms.min(max_elapsed_ms) as f32 / max_elapsed_ms as f32).clamp(0.0, 1.0)
    }
}

fn selected_run_bar_bounds(row_bounds: D2D_RECT_F) -> D2D_RECT_F {
    let top = (row_bounds.top + 22.0).min(row_bounds.bottom);
    let bottom = (row_bounds.top + 44.0).min(row_bounds.bottom).max(top);
    rect(row_bounds.left, top, row_bounds.right, bottom)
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
        ScheduleTrigger::LowMemory { threshold_percent } => {
            format!("Runs at {threshold_percent:.0}%+ memory while the app is running.")
        }
        ScheduleTrigger::Interval { minutes } => {
            format!("Runs every {minutes} min while the app is running.")
        }
        ScheduleTrigger::SignIn => "Runs at sign-in while the app is running.".to_string(),
    }
}

fn popup_help_lines(text: &str, available_width: f32) -> Vec<String> {
    if text.is_empty() || !available_width.is_finite() || available_width <= 0.0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
            continue;
        }
        let mut candidate = current.clone();
        candidate.push(' ');
        candidate.push_str(word);
        if charts::fit_text(&candidate, available_width, TYPE_CAPTION) == candidate {
            current = candidate;
        } else if lines.len() + 1 >= POPUP_HELP_MAX_LINES {
            current = candidate;
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn popup_help_height(trigger: ScheduleTrigger, available_width: f32) -> f32 {
    let lines = popup_help_lines(&schedule_trigger_help(trigger), available_width).len();
    lines.max(1) as f32 * POPUP_HELPER_HEIGHT
}

fn popup_disclosure_height(inner_width: f32) -> f32 {
    wrapped_caption_height(SCHEDULE_DISCLOSURE, inner_width, 3)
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
            "{} operations · cooldown {} min · {} protected{}",
            schedule.operations.len(),
            schedule.cooldown_minutes,
            schedule.protected_process_names.len(),
            last_run
                .as_deref()
                .map(|text| format!(" · {text}"))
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
                    format!("At sign-in · {base_detail}"),
                    ChipTone::Accent,
                ),
                ScheduleTrigger::LowMemory { threshold_percent } => (
                    "Memory".to_string(),
                    format!("When memory is at or above {threshold_percent:.0}%"),
                    format!("While running · {base_detail}"),
                    ChipTone::Accent,
                ),
                ScheduleTrigger::Interval { minutes } => {
                    match next_interval_slot_ms(schedule, now_unix_ms) {
                        Some(slot) if slot <= now_unix_ms => (
                            "Due now".to_string(),
                            "Due now at next evaluation".to_string(),
                            format!("Every {minutes} min · {base_detail}"),
                            ChipTone::Warning,
                        ),
                        Some(slot) => (
                            "Projected".to_string(),
                            format!("Next projected: {}", crate::clock::local_timestamp_ms(slot)),
                            format!("Every {minutes} min · {base_detail}"),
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

fn popup_toggle_row(
    y: f32,
    left: f32,
    right: f32,
    metrics: &PopupMetrics,
) -> ScheduleToggleRowLayout {
    let row = rect(left, y, right, y + metrics.toggle_row_h);
    let row_width = width(row).max(0.0);
    let row_height = height(row).max(0.0);
    let toggle_width = metrics.toggle_w.min(row_width).max(0.0);
    let toggle_height = metrics.toggle_h.min(row_height).max(0.0);
    let toggle_top = y + (row_height - toggle_height) / 2.0;
    let toggle = rect(
        (right - toggle_width).max(left),
        toggle_top,
        right,
        toggle_top + toggle_height,
    );
    let label_right = (toggle.left - SPACE_2).max(left);
    let label_height = metrics.label_h.min(row_height).max(0.0);
    let label_top = y + (row_height - label_height) / 2.0;
    let label = rect(left, label_top, label_right, label_top + label_height);
    let detail = rect(label.left, row.bottom, label.right, row.bottom);
    ScheduleToggleRowLayout {
        row,
        label,
        detail,
        toggle,
    }
}

fn popup_segment_row(
    y: f32,
    left: f32,
    right: f32,
    metrics: &PopupMetrics,
    control_height: f32,
) -> ScheduleSegmentRowLayout {
    let label = rect(left, y, right, y + metrics.label_h);
    let control_top = label.bottom + metrics.segment_label_gap;
    ScheduleSegmentRowLayout {
        label,
        control: rect(left, control_top, right, control_top + control_height),
    }
}

fn popup_adjust_row(
    y: f32,
    left: f32,
    right: f32,
    metrics: &PopupMetrics,
    stacked: bool,
) -> ScheduleAdjustRowLayout {
    let row_height = if stacked {
        metrics.adjust_stacked_height()
    } else {
        metrics.adjust_row_h
    };
    let row = rect(left, y, right, y + row_height);
    let row_width = width(row).max(0.0);
    let button = metrics.adjust_button.min(row_width / 3.0).max(0.0);
    let gap = metrics.adjust_gap.min(row_width / 8.0).max(0.0);
    let control_top = if stacked {
        y + metrics.label_h + metrics.adjust_stacked_gap
    } else {
        y + (row_height - button).max(0.0) / 2.0
    };
    let control_bottom = (control_top + button).min(row.bottom);
    let plus_left = (right - button).max(left);
    let plus = rect(plus_left, control_top, right.max(left), control_bottom);
    let max_value_width = (row_width - button * 2.0 - gap * 3.0).max(0.0);
    let value_width = metrics.adjust_value_w.min(max_value_width).max(0.0);
    let value_right = (plus.left - gap).max(left);
    let value_left = (value_right - value_width).max(left);
    let value_height = POPUP_LABEL_HEIGHT.min(button).max(0.0);
    let value_top = control_top + (button - value_height) / 2.0;
    let value = rect(
        value_left,
        value_top,
        value_right,
        (value_top + value_height).min(row.bottom),
    );
    let minus_right = (value.left - gap).max(left);
    let minus_left = (minus_right - button).max(left);
    let minus = rect(minus_left, control_top, minus_right, control_bottom);
    let label = if stacked {
        rect(
            left,
            y,
            right.max(left),
            (y + metrics.label_h).min(row.bottom),
        )
    } else {
        let label_right = (minus.left - gap).max(left);
        let label_height = POPUP_LABEL_HEIGHT.min(row_height).max(0.0);
        let label_top = y + (row_height - label_height) / 2.0;
        rect(left, label_top, label_right, label_top + label_height)
    };
    ScheduleAdjustRowLayout {
        row,
        label,
        value,
        minus,
        plus,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupDensity {
    Comfortable,
    Compact,
    Dense,
}

#[derive(Clone, Copy)]
struct PopupMetrics {
    pad_v: f32,
    title_subtitle_gap: f32,
    header_content_gap: f32,
    toggle_row_h: f32,
    toggle_w: f32,
    toggle_h: f32,
    after_enabled: f32,
    label_h: f32,
    label_gap: f32,
    field_h: f32,
    section_gap: f32,
    segment_label_gap: f32,
    segment_control_h: f32,
    segment_control_wrap_h: f32,
    segment_row_gap: f32,
    adjust_row_h: f32,
    adjust_stacked_gap: f32,
    adjust_button: f32,
    adjust_value_w: f32,
    adjust_gap: f32,
    help_gap: f32,
    list_row_h: f32,
    list_top_gap: f32,
    list_label_gap: f32,
    list_section_gap: f32,
    list_sub_gap: f32,
    footer_gap: f32,
    footer_button_h: f32,
    footer_stack_gap: f32,
    close_size: f32,
    chip_h: f32,
}

impl PopupMetrics {
    fn comfortable() -> Self {
        Self {
            pad_v: SPACE_5,
            title_subtitle_gap: SPACE_1,
            header_content_gap: SPACE_4,
            toggle_row_h: 28.0,
            toggle_w: 36.0,
            toggle_h: 20.0,
            after_enabled: SPACE_4,
            label_h: POPUP_LABEL_HEIGHT,
            label_gap: 6.0,
            field_h: 34.0,
            section_gap: 14.0,
            segment_label_gap: 6.0,
            segment_control_h: 34.0,
            segment_control_wrap_h: 46.0,
            segment_row_gap: 12.0,
            adjust_row_h: 34.0,
            adjust_stacked_gap: 4.0,
            adjust_button: 28.0,
            adjust_value_w: 52.0,
            adjust_gap: 8.0,
            help_gap: 8.0,
            list_row_h: 28.0,
            list_top_gap: SPACE_4,
            list_label_gap: 6.0,
            list_section_gap: SPACE_4,
            list_sub_gap: SPACE_2,
            footer_gap: SPACE_4,
            footer_button_h: 36.0,
            footer_stack_gap: 6.0,
            close_size: 28.0,
            chip_h: 20.0,
        }
    }

    fn compact() -> Self {
        Self {
            pad_v: 6.0,
            title_subtitle_gap: 2.0,
            header_content_gap: SPACE_2,
            toggle_row_h: 24.0,
            toggle_w: 34.0,
            toggle_h: 18.0,
            after_enabled: 10.0,
            label_h: POPUP_LABEL_HEIGHT,
            label_gap: 4.0,
            field_h: 30.0,
            section_gap: 10.0,
            segment_label_gap: 4.0,
            segment_control_h: 30.0,
            segment_control_wrap_h: 42.0,
            segment_row_gap: SPACE_2,
            adjust_row_h: 28.0,
            adjust_stacked_gap: 2.0,
            adjust_button: 24.0,
            adjust_value_w: 48.0,
            adjust_gap: SPACE_2,
            help_gap: 6.0,
            list_row_h: 24.0,
            list_top_gap: SPACE_2,
            list_label_gap: 4.0,
            list_section_gap: SPACE_2,
            list_sub_gap: SPACE_2,
            footer_gap: 6.0,
            footer_button_h: 30.0,
            footer_stack_gap: 4.0,
            close_size: 26.0,
            chip_h: 18.0,
        }
    }

    fn dense() -> Self {
        Self {
            pad_v: 4.0,
            title_subtitle_gap: 2.0,
            header_content_gap: 6.0,
            toggle_row_h: 20.0,
            toggle_w: 34.0,
            toggle_h: 18.0,
            after_enabled: 4.0,
            label_h: POPUP_LABEL_HEIGHT,
            label_gap: 2.0,
            field_h: 28.0,
            section_gap: 4.0,
            segment_label_gap: 2.0,
            segment_control_h: 28.0,
            segment_control_wrap_h: 40.0,
            segment_row_gap: 4.0,
            adjust_row_h: 26.0,
            adjust_stacked_gap: 2.0,
            adjust_button: 22.0,
            adjust_value_w: 44.0,
            adjust_gap: 6.0,
            help_gap: 2.0,
            list_row_h: 22.0,
            list_top_gap: 6.0,
            list_label_gap: 2.0,
            list_section_gap: 6.0,
            list_sub_gap: SPACE_2,
            footer_gap: 4.0,
            footer_button_h: 26.0,
            footer_stack_gap: 4.0,
            close_size: 24.0,
            chip_h: 18.0,
        }
    }

    fn for_density(density: PopupDensity) -> Self {
        match density {
            PopupDensity::Comfortable => Self::comfortable(),
            PopupDensity::Compact => Self::compact(),
            PopupDensity::Dense => Self::dense(),
        }
    }

    fn adjust_stacked_height(&self) -> f32 {
        self.label_h + self.adjust_stacked_gap + self.adjust_button
    }
}

#[derive(Clone, Copy)]
struct PopupGrid {
    margin: f32,
    card_width: f32,
    pad_h: f32,
    inner_width: f32,
    columns: usize,
    col_gap: f32,
    col_width: f32,
}

fn schedule_has_time_row(trigger: ScheduleTrigger) -> bool {
    matches!(
        trigger,
        ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. }
    )
}

fn schedule_has_value_row(trigger: ScheduleTrigger) -> bool {
    matches!(
        trigger,
        ScheduleTrigger::Interval { .. } | ScheduleTrigger::LowMemory { .. }
    )
}

fn popup_margin(window_width: f32) -> f32 {
    if window_width < 420.0 {
        SPACE_2
    } else {
        SPACE_3
    }
}

fn popup_horizontal_padding(card_width: f32) -> f32 {
    if card_width >= 600.0 {
        SPACE_5
    } else if card_width >= 320.0 {
        SPACE_4
    } else {
        SPACE_3
    }
}

fn popup_grid(window_width: f32) -> PopupGrid {
    let margin = popup_margin(window_width);
    let card_width = (window_width - margin * 2.0).max(0.0).min(POPUP_MAX_WIDTH);
    let pad_h = popup_horizontal_padding(card_width);
    let inner_width = (card_width - pad_h * 2.0).max(0.0);
    let columns = if inner_width >= 200.0 { 2 } else { 1 };
    let col_gap = if columns > 1 {
        if inner_width >= 520.0 {
            16.0
        } else if inner_width >= 340.0 {
            12.0
        } else {
            10.0
        }
    } else {
        0.0
    };
    let col_width = if columns > 1 {
        ((inner_width - col_gap) / 2.0).max(0.0)
    } else {
        inner_width
    };
    PopupGrid {
        margin,
        card_width,
        pad_h,
        inner_width,
        columns,
        col_gap,
        col_width,
    }
}

fn popup_header_height(metrics: &PopupMetrics) -> f32 {
    POPUP_TITLE_HEIGHT + metrics.title_subtitle_gap + POPUP_HELPER_HEIGHT
}

fn popup_segment_control_height(metrics: &PopupMetrics, column_width: f32) -> f32 {
    if column_width < POPUP_SEGMENT_WRAP_WIDTH {
        metrics.segment_control_wrap_h
    } else {
        metrics.segment_control_h
    }
}

fn popup_adjust_stacked(column_width: f32) -> bool {
    column_width < POPUP_ADJUST_INLINE_MIN_WIDTH
}

fn popup_list_sub_cols(right_width: f32, allow_subcols: bool) -> usize {
    if allow_subcols && right_width >= POPUP_LIST_SUBCOLUMN_MIN_WIDTH {
        2
    } else {
        1
    }
}

fn popup_toggle_list_height(metrics: &PopupMetrics, count: usize, sub_cols: usize) -> f32 {
    count.div_ceil(sub_cols.max(1)) as f32 * metrics.list_row_h
}

fn popup_left_height(
    metrics: &PopupMetrics,
    trigger: ScheduleTrigger,
    segment_control_h: f32,
    adjust_stacked: bool,
    help_height: f32,
) -> f32 {
    let mut height = metrics.toggle_row_h + metrics.after_enabled;
    height += metrics.label_h
        + metrics.label_gap
        + metrics.field_h
        + metrics.label_gap
        + POPUP_HELPER_HEIGHT;
    height += metrics.section_gap;
    height += metrics.label_h + metrics.segment_label_gap + segment_control_h;
    if schedule_has_time_row(trigger) {
        height += metrics.segment_row_gap
            + metrics.label_h
            + metrics.segment_label_gap
            + segment_control_h;
    }
    if schedule_has_value_row(trigger) {
        let adjust_h = if adjust_stacked {
            metrics.adjust_stacked_height()
        } else {
            metrics.adjust_row_h
        };
        height += metrics.segment_row_gap + adjust_h;
    }
    height += metrics.help_gap + help_height;
    height
}

fn popup_right_height(metrics: &PopupMetrics, cooldown_stacked: bool, sub_cols: usize) -> f32 {
    let cooldown_h = if cooldown_stacked {
        metrics.adjust_stacked_height()
    } else {
        metrics.adjust_row_h
    };
    let mut height = cooldown_h + metrics.list_top_gap;
    height +=
        metrics.label_h + metrics.list_label_gap + popup_toggle_list_height(metrics, 8, sub_cols);
    height += metrics.list_section_gap;
    height +=
        metrics.label_h + metrics.list_label_gap + popup_toggle_list_height(metrics, 3, sub_cols);
    height
}

fn popup_button_text_width(label: &str) -> f32 {
    label.chars().count() as f32
        * TYPE_BODY
        * POPUP_BUTTON_TEXT_FACTOR
        * charts::text_scale_factor()
}

fn popup_button_required_width(label: &str) -> f32 {
    POPUP_BUTTON_ICON
        + POPUP_BUTTON_ICON_GAP
        + popup_button_text_width(label)
        + POPUP_BUTTON_SIDE_PADDING * 2.0
}

fn popup_button_label_width(label: &str) -> f32 {
    popup_button_text_width(label) + POPUP_BUTTON_LABEL_SLACK * 2.0
}

fn popup_footer_widths(inner_width: f32) -> (f32, f32) {
    let mut discard_width = POPUP_DISCARD_WIDTH.max(popup_button_required_width("Discard"));
    let mut save_width = POPUP_SAVE_WIDTH
        .max(popup_button_required_width("Save"))
        .max(popup_button_required_width("Add"));
    if discard_width + SPACE_2 + save_width > inner_width {
        let available = (inner_width - SPACE_2).max(0.0);
        discard_width = (available * 0.5).min(POPUP_DISCARD_WIDTH).max(0.0);
        save_width = (available - discard_width).min(POPUP_SAVE_WIDTH).max(0.0);
    }
    (discard_width, save_width)
}

fn popup_footer_inline(inner_width: f32, discard_width: f32, save_width: f32) -> bool {
    inner_width + 0.001 >= POPUP_FOOTER_NOTE_WIDTH + SPACE_2 + discard_width + SPACE_2 + save_width
}

fn popup_footer_height(metrics: &PopupMetrics, inline: bool) -> f32 {
    if inline {
        metrics.footer_button_h
    } else {
        POPUP_FOOTER_NOTE_HEIGHT + metrics.footer_stack_gap + metrics.footer_button_h
    }
}

fn popup_desired_height(
    window_width: f32,
    trigger: ScheduleTrigger,
    density: PopupDensity,
    allow_subcols: bool,
    include_disclosure: bool,
) -> f32 {
    let metrics = PopupMetrics::for_density(density);
    let grid = popup_grid(window_width);
    let left_width = if grid.columns > 1 {
        grid.col_width
    } else {
        grid.inner_width
    };
    let right_width = left_width;
    let left_segment_h = popup_segment_control_height(&metrics, left_width);
    let left_stacked = popup_adjust_stacked(left_width);
    let right_stacked = popup_adjust_stacked(right_width);
    let sub_cols = popup_list_sub_cols(right_width, allow_subcols);
    let left_help_height = popup_help_height(trigger, left_width);
    let left_height = popup_left_height(
        &metrics,
        trigger,
        left_segment_h,
        left_stacked,
        left_help_height,
    );
    let right_height = popup_right_height(&metrics, right_stacked, sub_cols);
    let content_height = if grid.columns > 1 {
        left_height.max(right_height)
    } else {
        left_height + SPACE_3 + right_height
    };
    let (discard_width, save_width) = popup_footer_widths(grid.inner_width);
    let inline = popup_footer_inline(grid.inner_width, discard_width, save_width);
    let footer_height = popup_footer_height(&metrics, inline);
    let disclosure_extra = if include_disclosure {
        popup_disclosure_height(grid.inner_width) + POPUP_DISCLOSURE_GAP
    } else {
        0.0
    };
    metrics.pad_v * 2.0
        + popup_header_height(&metrics)
        + metrics.header_content_gap
        + content_height
        + metrics.footer_gap
        + disclosure_extra
        + footer_height
}

fn popup_layout_with(
    window: D2D_RECT_F,
    trigger: ScheduleTrigger,
    density: PopupDensity,
    allow_subcols: bool,
    include_disclosure: bool,
) -> SchedulePopupLayout {
    let metrics = PopupMetrics::for_density(density);
    let window_width = width(window).max(0.0);
    let window_height = height(window).max(0.0);
    let grid = popup_grid(window_width);
    let card_left = window.left + (window_width - grid.card_width) / 2.0;
    let available_height = (window_height - grid.margin * 2.0).max(0.0);
    let left_width = if grid.columns > 1 {
        grid.col_width
    } else {
        grid.inner_width
    };
    let right_width = left_width;
    let left_segment_h = popup_segment_control_height(&metrics, left_width);
    let left_adjust_stacked = popup_adjust_stacked(left_width);
    let right_adjust_stacked = popup_adjust_stacked(right_width);
    let sub_cols = popup_list_sub_cols(right_width, allow_subcols);
    let left_help_height = popup_help_height(trigger, left_width);
    let left_height = popup_left_height(
        &metrics,
        trigger,
        left_segment_h,
        left_adjust_stacked,
        left_help_height,
    );
    let right_height = popup_right_height(&metrics, right_adjust_stacked, sub_cols);
    let content_height = if grid.columns > 1 {
        left_height.max(right_height)
    } else {
        left_height + SPACE_3 + right_height
    };
    let (discard_width, save_width) = popup_footer_widths(grid.inner_width);
    let footer_inline = popup_footer_inline(grid.inner_width, discard_width, save_width);
    let footer_height = popup_footer_height(&metrics, footer_inline);
    let header_height = popup_header_height(&metrics);
    let disclosure_height = if include_disclosure {
        popup_disclosure_height(grid.inner_width)
    } else {
        0.0
    };
    let disclosure_extra = if include_disclosure {
        disclosure_height + POPUP_DISCLOSURE_GAP
    } else {
        0.0
    };
    let desired_height = metrics.pad_v * 2.0
        + header_height
        + metrics.header_content_gap
        + content_height
        + metrics.footer_gap
        + disclosure_extra
        + footer_height;
    let card_height = desired_height.min(available_height);
    let card_top = window.top + grid.margin + (available_height - card_height) / 2.0;
    let bounds = rect(
        card_left,
        card_top,
        card_left + grid.card_width,
        card_top + card_height,
    );
    let inner_left = card_left + grid.pad_h;
    let inner_right = (card_left + grid.card_width - grid.pad_h).max(inner_left);
    let header_top = bounds.top + metrics.pad_v;
    let close_size = metrics
        .close_size
        .min(grid.inner_width)
        .min(height(bounds))
        .max(0.0);
    let close_top = header_top + ((POPUP_TITLE_HEIGHT - close_size).max(0.0) / 2.0);
    let close = rect(
        (inner_right - close_size).max(inner_left),
        close_top,
        inner_right,
        close_top + close_size,
    );
    let title_right = (close.left - SPACE_2).max(inner_left);
    let chip_width = if grid.inner_width >= 240.0 {
        charts::badge_width("Draft").min(width(rect(
            inner_left,
            header_top,
            title_right,
            header_top + POPUP_TITLE_HEIGHT,
        )))
    } else {
        0.0
    };
    let draft_chip = if chip_width > 0.0 {
        let chip_top = header_top + ((POPUP_TITLE_HEIGHT - metrics.chip_h).max(0.0) / 2.0);
        Some(rect(
            title_right - chip_width,
            chip_top,
            title_right,
            chip_top + metrics.chip_h,
        ))
    } else {
        None
    };
    let title = rect(
        inner_left,
        header_top,
        draft_chip.map_or(title_right, |chip| (chip.left - SPACE_2).max(inner_left)),
        header_top + POPUP_TITLE_HEIGHT,
    );
    let subtitle_top = header_top + POPUP_TITLE_HEIGHT + metrics.title_subtitle_gap;
    let subtitle = rect(
        inner_left,
        subtitle_top,
        inner_right,
        subtitle_top + POPUP_HELPER_HEIGHT,
    );
    let content_top = subtitle.bottom + metrics.header_content_gap;

    let left = inner_left;
    let left_right = if grid.columns > 1 {
        (inner_left + left_width).min(inner_right)
    } else {
        inner_right
    };
    let mut left_y = content_top;
    let enabled_row = popup_toggle_row(left_y, left, left_right, &metrics);
    left_y += metrics.toggle_row_h + metrics.after_enabled;
    let name_label = rect(left, left_y, left_right, left_y + metrics.label_h);
    left_y += metrics.label_h + metrics.label_gap;
    let name_field = rect(left, left_y, left_right, left_y + metrics.field_h);
    left_y += metrics.field_h + metrics.label_gap;
    let validation = rect(left, left_y, left_right, left_y + POPUP_HELPER_HEIGHT);
    left_y += POPUP_HELPER_HEIGHT + metrics.section_gap;
    let trigger_row = popup_segment_row(left_y, left, left_right, &metrics, left_segment_h);
    left_y += metrics.label_h + metrics.segment_label_gap + left_segment_h;
    let time_row = if schedule_has_time_row(trigger) {
        left_y += metrics.segment_row_gap;
        let row = popup_segment_row(left_y, left, left_right, &metrics, left_segment_h);
        left_y += metrics.label_h + metrics.segment_label_gap + left_segment_h;
        Some(row)
    } else {
        None
    };
    let value_row = if schedule_has_value_row(trigger) {
        left_y += metrics.segment_row_gap;
        let row = popup_adjust_row(left_y, left, left_right, &metrics, left_adjust_stacked);
        left_y += if left_adjust_stacked {
            metrics.adjust_stacked_height()
        } else {
            metrics.adjust_row_h
        };
        Some(row)
    } else {
        None
    };
    left_y += metrics.help_gap;
    let help_height = popup_help_height(trigger, (left_right - left).max(0.0));
    let help = rect(left, left_y, left_right, left_y + help_height);
    let left_bottom = help.bottom;

    let right_left = if grid.columns > 1 {
        inner_left + left_width + grid.col_gap
    } else {
        inner_left
    };
    let right_col_width = if grid.columns > 1 {
        left_width
    } else {
        grid.inner_width
    };
    let right_right = (right_left + right_col_width)
        .min(inner_right)
        .max(right_left);
    let mut right_y = if grid.columns > 1 {
        content_top
    } else {
        left_bottom + SPACE_3
    };
    let cooldown_row = popup_adjust_row(
        right_y,
        right_left,
        right_right,
        &metrics,
        right_adjust_stacked,
    );
    right_y += if right_adjust_stacked {
        metrics.adjust_stacked_height()
    } else {
        metrics.adjust_row_h
    };
    right_y += metrics.list_top_gap;
    let operations_label = rect(right_left, right_y, right_right, right_y + metrics.label_h);
    right_y += metrics.label_h + metrics.list_label_gap;
    let operations_top = right_y;
    let sub_gap = metrics.list_sub_gap;
    let column_width = width(rect(right_left, right_y, right_right, right_y + 1.0));
    let sub_width = if sub_cols == 2 {
        ((column_width - sub_gap) / 2.0).max(0.0)
    } else {
        column_width
    };
    let operation_rows = std::array::from_fn(|index| {
        let column = index % sub_cols;
        let line = index / sub_cols;
        let row_left = right_left + column as f32 * (sub_width + sub_gap);
        popup_toggle_row(
            operations_top + line as f32 * metrics.list_row_h,
            row_left,
            (row_left + sub_width).min(right_right),
            &metrics,
        )
    });
    let ops_lines = 8usize.div_ceil(sub_cols.max(1));
    right_y = operations_top + ops_lines as f32 * metrics.list_row_h + metrics.list_section_gap;
    let protected_label = rect(right_left, right_y, right_right, right_y + metrics.label_h);
    right_y += metrics.label_h + metrics.list_label_gap;
    let protected_top = right_y;
    let protected_rows = std::array::from_fn(|index| {
        let column = index % sub_cols;
        let line = index / sub_cols;
        let row_left = right_left + column as f32 * (sub_width + sub_gap);
        popup_toggle_row(
            protected_top + line as f32 * metrics.list_row_h,
            row_left,
            (row_left + sub_width).min(right_right),
            &metrics,
        )
    });
    let protected_lines = 3usize.div_ceil(sub_cols.max(1));
    right_y = protected_top + protected_lines as f32 * metrics.list_row_h;
    let content_bottom = if grid.columns > 1 {
        left_bottom.max(right_y)
    } else {
        right_y
    };

    let footer_top = content_bottom + metrics.footer_gap;
    let disclosure = include_disclosure.then(|| {
        rect(
            inner_left,
            footer_top,
            inner_right,
            footer_top + disclosure_height,
        )
    });
    let actions_top = footer_top + disclosure_extra;
    let button_top = if footer_inline {
        actions_top
    } else {
        actions_top + POPUP_FOOTER_NOTE_HEIGHT + metrics.footer_stack_gap
    };
    let save = rect(
        (inner_right - save_width).max(inner_left),
        button_top,
        inner_right,
        button_top + metrics.footer_button_h,
    );
    let discard_right = (save.left - SPACE_2).max(inner_left);
    let discard_left = (discard_right - discard_width).max(inner_left);
    let discard = rect(
        discard_left,
        button_top,
        discard_right,
        button_top + metrics.footer_button_h,
    );
    let footer_note = if footer_inline {
        let note_top =
            actions_top + ((metrics.footer_button_h - POPUP_FOOTER_NOTE_HEIGHT).max(0.0) / 2.0);
        rect(
            inner_left,
            note_top,
            (inner_left + POPUP_FOOTER_NOTE_WIDTH).min((discard.left - SPACE_2).max(inner_left)),
            note_top + POPUP_FOOTER_NOTE_HEIGHT,
        )
    } else {
        rect(
            inner_left,
            actions_top,
            (inner_left + POPUP_FOOTER_NOTE_WIDTH).min(inner_right),
            actions_top + POPUP_FOOTER_NOTE_HEIGHT,
        )
    };

    SchedulePopupLayout {
        bounds,
        title,
        draft_chip,
        subtitle,
        close,
        enabled_row,
        name_label,
        name_field,
        validation,
        trigger_row,
        time_row,
        value_row,
        help,
        cooldown_row,
        operations_label,
        operation_rows,
        protected_label,
        protected_rows,
        disclosure,
        footer_note,
        discard,
        save,
        content_bottom,
    }
}

/// Measures the Add/Edit schedule popup inside `window`. The comfortable
/// layout is used when it fits; shorter windows fall back to compact and then
/// dense spacing (with list sub-columns as the last resort) so the single-page
/// popup stays inside the window without overlapping controls.
pub fn popup_layout(window: D2D_RECT_F, trigger: ScheduleTrigger) -> SchedulePopupLayout {
    let window_width = width(window).max(0.0);
    let window_height = height(window).max(0.0);
    let margin = popup_margin(window_width);
    let available_height = (window_height - margin * 2.0).max(0.0);
    for (density, allow_subcols) in [
        (PopupDensity::Comfortable, false),
        (PopupDensity::Compact, false),
        (PopupDensity::Dense, false),
        (PopupDensity::Dense, true),
    ] {
        let desired = popup_desired_height(window_width, trigger, density, allow_subcols, true);
        if desired <= available_height + 0.001 {
            return popup_layout_with(window, trigger, density, allow_subcols, true);
        }
    }
    popup_layout_with(window, trigger, PopupDensity::Dense, true, false)
}

/// Pointer hit testing for the schedule popup. Controls win over the card,
/// and anything outside the card is backdrop dismissal.
pub fn popup_hit(layout: &SchedulePopupLayout, x: f32, y: f32) -> SchedulePopupHit {
    for control in popup_controls(layout) {
        if contains(control.bounds, x, y) {
            return SchedulePopupHit::Control {
                action: control.action,
                focus: control.focus,
            };
        }
    }
    if contains(layout.bounds, x, y) {
        SchedulePopupHit::Card
    } else {
        SchedulePopupHit::Backdrop
    }
}

/// Every clickable control in popup order with labels for accessibility.
pub fn popup_controls(layout: &SchedulePopupLayout) -> Vec<PopupControl> {
    let mut controls = Vec::new();
    controls.push(PopupControl {
        bounds: layout.close,
        action: Action::Command(PageCommand::DiscardScheduleDraft),
        focus: SCHEDULE_POPUP_CLOSE_FOCUS,
        label: "Discard draft and close",
    });
    controls.push(PopupControl {
        bounds: layout.discard,
        action: Action::Command(PageCommand::DiscardScheduleDraft),
        focus: SCHEDULE_DISCARD_FOCUS,
        label: "Discard draft",
    });
    controls.push(PopupControl {
        bounds: layout.save,
        action: Action::Command(PageCommand::SaveScheduleDraft),
        focus: SCHEDULE_SAVE_FOCUS,
        label: "Save schedule",
    });
    controls.push(PopupControl {
        bounds: layout.enabled_row.row,
        action: Action::Command(PageCommand::ToggleSelectedSchedule),
        focus: SCHEDULE_ENABLED_FOCUS,
        label: "Schedule enabled",
    });
    controls.push(PopupControl {
        bounds: layout.name_field,
        action: Action::Command(PageCommand::BeginScheduleNameEdit),
        focus: SCHEDULE_NAME_FOCUS,
        label: "Schedule name",
    });
    for (index, focus) in SCHEDULE_TRIGGER_FOCUS.iter().enumerate() {
        if let Some(bounds) = segment_rect(
            layout.trigger_row.control,
            index,
            SCHEDULE_TRIGGER_FOCUS.len(),
        ) {
            controls.push(PopupControl {
                bounds,
                action: Action::Command(PageCommand::SetScheduleTriggerKind(index == 0)),
                focus: *focus,
                label: if index == 0 {
                    "Memory-level trigger"
                } else {
                    "Time-based trigger"
                },
            });
        }
    }
    if let Some(row) = &layout.time_row {
        for (index, focus) in SCHEDULE_TIME_FOCUS.iter().enumerate() {
            if let Some(bounds) = segment_rect(row.control, index, SCHEDULE_TIME_FOCUS.len()) {
                controls.push(PopupControl {
                    bounds,
                    action: Action::Command(PageCommand::SetSelectedScheduleTrigger(index as u8)),
                    focus: *focus,
                    label: if index == 0 {
                        "At sign-in trigger"
                    } else {
                        "Every interval trigger"
                    },
                });
            }
        }
    }
    if let Some(row) = &layout.value_row {
        controls.push(PopupControl {
            bounds: row.minus,
            action: Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            focus: SCHEDULE_VALUE_MINUS_FOCUS,
            label: "Lower schedule trigger value",
        });
        controls.push(PopupControl {
            bounds: row.plus,
            action: Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            focus: SCHEDULE_VALUE_PLUS_FOCUS,
            label: "Raise schedule trigger value",
        });
    }
    controls.push(PopupControl {
        bounds: layout.cooldown_row.minus,
        action: Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
        focus: SCHEDULE_COOLDOWN_MINUS_FOCUS,
        label: "Lower schedule cooldown",
    });
    controls.push(PopupControl {
        bounds: layout.cooldown_row.plus,
        action: Action::Command(PageCommand::AdjustScheduleCooldown(5)),
        focus: SCHEDULE_COOLDOWN_PLUS_FOCUS,
        label: "Raise schedule cooldown",
    });
    for (index, row) in layout.operation_rows.iter().enumerate() {
        controls.push(PopupControl {
            bounds: row.row,
            action: Action::Command(PageCommand::ToggleScheduleOperation(index)),
            focus: SCHEDULE_OP_FOCUS[index],
            label: match index {
                0 => "Schedule operation 1",
                1 => "Schedule operation 2",
                2 => "Schedule operation 3",
                3 => "Schedule operation 4",
                4 => "Schedule operation 5",
                5 => "Schedule operation 6",
                6 => "Schedule operation 7",
                _ => "Schedule operation 8",
            },
        });
    }
    for (index, row) in layout.protected_rows.iter().enumerate() {
        controls.push(PopupControl {
            bounds: row.row,
            action: Action::Command(PageCommand::ToggleScheduleProtected(index)),
            focus: SCHEDULE_PROTECTED_FOCUS[index],
            label: match index {
                0 => "Protect explorer.exe in this schedule",
                1 => "Protect csrss.exe in this schedule",
                _ => "Protect dwm.exe in this schedule",
            },
        });
    }
    controls
}

/// Focus order trapped inside the popup overlay for one trigger shape.
pub fn popup_focus_order(trigger: ScheduleTrigger) -> Vec<FocusId> {
    let mut order = vec![
        SCHEDULE_NAME_FOCUS,
        SCHEDULE_ENABLED_FOCUS,
        SCHEDULE_TRIGGER_FOCUS[0],
        SCHEDULE_TRIGGER_FOCUS[1],
    ];
    if schedule_has_time_row(trigger) {
        order.extend(SCHEDULE_TIME_FOCUS);
    }
    if schedule_has_value_row(trigger) {
        order.push(SCHEDULE_VALUE_MINUS_FOCUS);
        order.push(SCHEDULE_VALUE_PLUS_FOCUS);
    }
    order.push(SCHEDULE_COOLDOWN_MINUS_FOCUS);
    order.push(SCHEDULE_COOLDOWN_PLUS_FOCUS);
    order.extend(SCHEDULE_OP_FOCUS);
    order.extend(SCHEDULE_PROTECTED_FOCUS);
    order.push(SCHEDULE_DISCARD_FOCUS);
    order.push(SCHEDULE_SAVE_FOCUS);
    order.push(SCHEDULE_POPUP_CLOSE_FOCUS);
    order
}

/// Keyboard activation for one popup focus target, excluding Save/Discard/Close.
pub fn popup_focus_command(focus: FocusId) -> Option<PageCommand> {
    if focus == SCHEDULE_NAME_FOCUS {
        return Some(PageCommand::BeginScheduleNameEdit);
    }
    if focus == SCHEDULE_ENABLED_FOCUS {
        return Some(PageCommand::ToggleSelectedSchedule);
    }
    if focus == SCHEDULE_TRIGGER_FOCUS[0] {
        return Some(PageCommand::SetScheduleTriggerKind(true));
    }
    if focus == SCHEDULE_TRIGGER_FOCUS[1] {
        return Some(PageCommand::SetScheduleTriggerKind(false));
    }
    if focus == SCHEDULE_TIME_FOCUS[0] {
        return Some(PageCommand::SetSelectedScheduleTrigger(0));
    }
    if focus == SCHEDULE_TIME_FOCUS[1] {
        return Some(PageCommand::SetSelectedScheduleTrigger(1));
    }
    if focus == SCHEDULE_VALUE_MINUS_FOCUS {
        return Some(PageCommand::AdjustScheduleTriggerValue(-5));
    }
    if focus == SCHEDULE_VALUE_PLUS_FOCUS {
        return Some(PageCommand::AdjustScheduleTriggerValue(5));
    }
    if focus == SCHEDULE_COOLDOWN_MINUS_FOCUS {
        return Some(PageCommand::AdjustScheduleCooldown(-5));
    }
    if focus == SCHEDULE_COOLDOWN_PLUS_FOCUS {
        return Some(PageCommand::AdjustScheduleCooldown(5));
    }
    if let Some(index) = SCHEDULE_OP_FOCUS.iter().position(|id| *id == focus) {
        return Some(PageCommand::ToggleScheduleOperation(index));
    }
    if let Some(index) = SCHEDULE_PROTECTED_FOCUS.iter().position(|id| *id == focus) {
        return Some(PageCommand::ToggleScheduleProtected(index));
    }
    None
}

/// Resolves a stable accessibility node id to a popup focus target.
pub fn popup_focus_by_id(id: &str) -> Option<FocusId> {
    let mut candidates = vec![
        SCHEDULE_NAME_FOCUS,
        SCHEDULE_ENABLED_FOCUS,
        SCHEDULE_TRIGGER_FOCUS[0],
        SCHEDULE_TRIGGER_FOCUS[1],
        SCHEDULE_TIME_FOCUS[0],
        SCHEDULE_TIME_FOCUS[1],
        SCHEDULE_VALUE_MINUS_FOCUS,
        SCHEDULE_VALUE_PLUS_FOCUS,
        SCHEDULE_COOLDOWN_MINUS_FOCUS,
        SCHEDULE_COOLDOWN_PLUS_FOCUS,
        SCHEDULE_DISCARD_FOCUS,
        SCHEDULE_SAVE_FOCUS,
        SCHEDULE_POPUP_CLOSE_FOCUS,
    ];
    candidates.extend(SCHEDULE_OP_FOCUS);
    candidates.extend(SCHEDULE_PROTECTED_FOCUS);
    candidates.into_iter().find(|focus| focus.as_str() == id)
}

fn wrapped_caption_lines(text: &str, available_width: f32, max_lines: usize) -> Vec<String> {
    if text.is_empty() || available_width <= 0.0 || max_lines == 0 {
        return Vec::new();
    }
    let char_width = (TYPE_CAPTION * 0.62).max(1.0);
    let max_chars = charts::chars_for_width(available_width, char_width).max(8);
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
    schedule_count: usize,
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
            let legend_height = wrapped_caption_height(CALENDAR_LEGEND, inner_width, 3);
            calendar_legend = rect(
                inner_left,
                calendar_y,
                inner_right,
                calendar_y + legend_height,
            );
            calendar_y = calendar_legend.bottom + SPACE_2;
            let nav_height = 32.0_f32.min(inner_width);
            let prev_width = 32.0_f32.min(inner_width);
            calendar_prev = rect(
                inner_left,
                calendar_y,
                inner_left + prev_width,
                calendar_y + nav_height,
            );
            let today_width = 82.0_f32.min((inner_width - prev_width).max(0.0));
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

    // Compact Schedules card: Add button plus one Edit/Remove row per schedule.
    let add_width = 132.0_f32.min(inner_width);
    let schedules_add = rect(
        (inner_right - add_width).max(inner_left),
        y + 12.0,
        inner_right,
        y + 12.0 + SCHEDULE_LIST_ADD_HEIGHT,
    );
    let schedules_title = rect(
        inner_left,
        y + 16.0,
        (schedules_add.left - SPACE_2).max(inner_left),
        y + 38.0,
    );
    let subtitle_top = schedules_add.bottom + SPACE_2;
    let schedules_subtitle = rect(
        inner_left,
        subtitle_top,
        inner_right,
        subtitle_top + wrapped_caption_height(SCHEDULE_DISCLOSURE, inner_width, 3),
    );
    let list_top = schedules_subtitle.bottom + SPACE_2;
    let schedule_rows: Vec<ScheduleListRowLayout> = (0..schedule_count)
        .map(|index| {
            let top = list_top + index as f32 * SCHEDULE_ROW_HEIGHT;
            let row = rect(inner_left, top, inner_right, top + SCHEDULE_ROW_HEIGHT);
            let button_top = top + (SCHEDULE_ROW_HEIGHT - SCHEDULE_ROW_BUTTON_SIZE) / 2.0;
            let remove = rect(
                (inner_right - SCHEDULE_ROW_BUTTON_SIZE).max(inner_left),
                button_top,
                inner_right,
                button_top + SCHEDULE_ROW_BUTTON_SIZE,
            );
            let edit = rect(
                (remove.left - SPACE_2 - SCHEDULE_ROW_BUTTON_SIZE).max(inner_left),
                button_top,
                (remove.left - SPACE_2).max(inner_left),
                button_top + SCHEDULE_ROW_BUTTON_SIZE,
            );
            let text_right = (edit.left - SPACE_2).max(inner_left);
            ScheduleListRowLayout {
                row,
                name: rect(inner_left, top + 4.0, text_right, top + 22.0),
                detail: rect(inner_left, top + 24.0, text_right, top + 40.0),
                edit,
                remove,
            }
        })
        .collect();
    let schedules_message = if schedule_count == 0 {
        Some(rect(
            inner_left,
            list_top,
            inner_right,
            list_top + EDITOR_EMPTY_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let schedules_body_bottom = schedules_message
        .map(|bounds| bounds.bottom)
        .or_else(|| schedule_rows.last().map(|row| row.row.bottom))
        .unwrap_or(list_top);
    let schedules_card = rect(0.0, y, width, schedules_body_bottom + SPACE_4);
    let content_height = schedules_card.bottom + BOTTOM_PADDING;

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
        schedules_card,
        schedules_title,
        schedules_subtitle,
        schedules_add,
        schedules_message,
        schedule_rows,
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
            Some("Memory-only activity: runs are not saved in this temporary view.".to_string())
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
    layout_for(
        context.content_width,
        calendar.as_ref(),
        selected_run_count,
        upcoming.len(),
        activity_notice_text(context).is_some(),
        schedules.len(),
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

fn draw_popup_help(canvas: &Canvas<'_>, bounds: D2D_RECT_F, text: &str) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    for (index, line) in popup_help_lines(text, width(bounds)).iter().enumerate() {
        let top = bounds.top + index as f32 * POPUP_HELPER_HEIGHT;
        if top >= bounds.bottom {
            break;
        }
        let line_bounds = rect(
            bounds.left,
            top,
            bounds.right,
            (top + POPUP_HELPER_HEIGHT).min(bounds.bottom),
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
    let centers = calendar_dot_centers(bounds, summary.recorded_runs);
    if centers.is_empty() {
        return;
    }
    let mut drawn = 0usize;
    for (count, brush) in [
        (summary.success_runs, brush_ref(&canvas.brushes.mint)),
        (summary.partial_runs, brush_ref(&canvas.brushes.amber)),
        (summary.failed_runs, brush_ref(&canvas.brushes.rose)),
        (summary.neutral_runs, brush_ref(&canvas.brushes.muted)),
    ] {
        for _ in 0..count {
            let Some(&(cx, cy)) = centers.get(drawn) else {
                break;
            };
            canvas.fill_circle(cx, cy, CALENDAR_DOT_RADIUS, brush);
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
    if width(measured.calendar_legend) > 0.0 {
        let legend = screen_rect(
            context.viewport,
            measured.calendar_legend,
            context.scroll_offset,
        );
        draw_wrapped_caption(canvas, legend, CALENDAR_LEGEND, 3);
    }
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
    if let Some(note) = measured.calendar_note {
        let note = screen_rect(context.viewport, note, context.scroll_offset);
        draw_wrapped_caption(canvas, note, CALENDAR_NAVIGATION_NOTE, 3);
    }
}

fn draw_selected_run_row(
    canvas: &Canvas<'_>,
    record: &ActivityRecord,
    row_bounds: D2D_RECT_F,
    max_elapsed_ms: u64,
) {
    let (status, tone) = record_status(record);
    let chip_width = charts::badge_width(status).min(width(row_bounds));
    let chip_bounds = rect(
        row_bounds.right - chip_width,
        row_bounds.top + 4.0,
        row_bounds.right,
        row_bounds.top + 22.0,
    );
    let heading_bounds = rect(
        row_bounds.left,
        row_bounds.top + 5.0,
        (chip_bounds.left - SPACE_2).max(row_bounds.left),
        row_bounds.top + 23.0,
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
    let total = record.succeeded_count + record.failed_count;
    let bar_label = format!(
        "{} · {}/{} ops",
        format_duration_ms(record.elapsed_ms),
        record.succeeded_count,
        total
    );
    let bar_value = signed_bytes(record.available_change_bytes());
    let bar_bounds = selected_run_bar_bounds(row_bounds);
    let fraction = run_duration_fraction(record.elapsed_ms, max_elapsed_ms);
    draw_bar_row(canvas, bar_bounds, &bar_label, &bar_value, fraction);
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
    let max_elapsed_ms = records
        .iter()
        .map(|record| record.elapsed_ms)
        .max()
        .unwrap_or(0);
    for (record, row) in records.iter().zip(measured.selected_rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        if row_bounds.bottom <= card.top || row_bounds.top >= card.bottom {
            continue;
        }
        draw_selected_run_row(canvas, record, row_bounds, max_elapsed_ms);
    }
}

fn draw_upcoming_row(canvas: &Canvas<'_>, entry: &UpcomingEntry, row_bounds: D2D_RECT_F) {
    let chip_width = charts::badge_width(&entry.status).min(width(row_bounds));
    let chip_bounds = rect(
        row_bounds.right - chip_width,
        row_bounds.top + 4.0,
        row_bounds.right,
        row_bounds.top + 22.0,
    );
    let name_bounds = rect(
        row_bounds.left,
        row_bounds.top + 5.0,
        (chip_bounds.left - SPACE_2).max(row_bounds.left),
        row_bounds.top + 21.0,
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
        row_bounds.top + 23.0,
        row_bounds.right,
        row_bounds.top + 38.0,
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
        row_bounds.top + 40.0,
        row_bounds.right,
        row_bounds.top + 55.0,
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

fn schedule_row_detail(schedule: &CleanupSchedule) -> String {
    format!(
        "{} · {} · {} ops",
        if schedule.enabled {
            "Enabled"
        } else {
            "Disabled"
        },
        schedule_trigger_summary(schedule.trigger, schedule.cooldown_minutes),
        schedule.operations.len()
    )
}

fn draw_schedule_list_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &ScheduleLayout,
    schedules: &[CleanupSchedule],
) {
    let card = screen_rect(
        context.viewport,
        measured.schedules_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.schedules_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Sliders, title, "Schedules");
    draw_command_button_icon(
        canvas,
        context,
        measured.schedules_add,
        Icon::Plus,
        "Add schedule",
        ButtonKind::Primary,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    let subtitle = screen_rect(
        context.viewport,
        measured.schedules_subtitle,
        context.scroll_offset,
    );
    draw_wrapped_caption(canvas, subtitle, SCHEDULE_DISCLOSURE, 3);
    if let Some(message) = measured.schedules_message {
        draw_message(
            canvas,
            screen_rect(context.viewport, message, context.scroll_offset),
            EDITOR_EMPTY_MESSAGE,
            false,
        );
    }
    for (index, (schedule, row)) in schedules
        .iter()
        .zip(measured.schedule_rows.iter())
        .enumerate()
    {
        let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
        if row_bounds.bottom <= card.top || row_bounds.top >= card.bottom {
            continue;
        }
        let name_bounds = screen_rect(context.viewport, row.name, context.scroll_offset);
        let name = if schedule.name.trim().is_empty() {
            "(Unnamed schedule)"
        } else {
            schedule.name.as_str()
        };
        canvas.text_small(
            &charts::fit_text(name, width(name_bounds), TYPE_SMALL),
            name_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        let detail_bounds = screen_rect(context.viewport, row.detail, context.scroll_offset);
        let detail = schedule_row_detail(schedule);
        canvas.text_caption(
            &charts::fit_text(&detail, width(detail_bounds), TYPE_CAPTION),
            detail_bounds,
            brush_ref(&canvas.brushes.muted),
        );
        let edit_bounds = screen_rect(context.viewport, row.edit, context.scroll_offset);
        paint_icon_button_feedback(
            canvas,
            context,
            edit_bounds,
            Icon::Sliders,
            ButtonKind::Secondary,
            Action::Command(PageCommand::EditSchedule(index)),
            None,
            true,
        );
        let remove_bounds = screen_rect(context.viewport, row.remove, context.scroll_offset);
        paint_icon_button_feedback(
            canvas,
            context,
            remove_bounds,
            Icon::Trash,
            ButtonKind::Danger,
            Action::Command(PageCommand::RemoveSchedule(index)),
            None,
            true,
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
}

/// Paints the modal Add/Edit schedule draft popup over the page and dim
/// backdrop. All geometry is measured in client DIPs from the window bounds so
/// resizing and page scroll never move the popup.
pub fn paint_popup(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    window: D2D_RECT_F,
    draft: &ScheduleDraft,
) {
    if width(window) <= 0.0 || height(window) <= 0.0 {
        return;
    }
    canvas.fill_rect(window, brush_ref(&canvas.brushes.veil));
    let layout = popup_layout(window, draft.schedule.trigger);
    if width(layout.bounds) <= 0.0 || height(layout.bounds) <= 0.0 {
        return;
    }
    canvas.fill_round(
        layout.bounds,
        RADIUS_DIALOG,
        brush_ref(&canvas.brushes.card),
    );
    canvas.stroke_round(
        layout.bounds,
        RADIUS_DIALOG,
        brush_ref(&canvas.brushes.border),
        1.0,
    );
    let popup_context = PageContext {
        viewport: rect(0.0, 0.0, width(window), height(window)),
        scroll_offset: 0.0,
        hover: context.hover,
        ..*context
    };

    let title = if draft.original_index.is_some() {
        "Edit schedule"
    } else {
        "Add schedule"
    };
    draw_card_title(canvas, Icon::Sliders, layout.title, title);
    if let Some(chip) = layout.draft_chip {
        if width(chip) > 0.0 && height(chip) > 0.0 {
            canvas.chip(chip, "Draft", ChipTone::Warning);
        }
    }
    canvas.text_caption(
        &charts::fit_text(
            "Draft · changes are not saved yet.",
            width(layout.subtitle),
            TYPE_CAPTION,
        ),
        layout.subtitle,
        brush_ref(&canvas.brushes.amber),
    );
    paint_icon_button_feedback(
        canvas,
        &popup_context,
        layout.close,
        Icon::Cross,
        ButtonKind::Secondary,
        Action::Command(PageCommand::DiscardScheduleDraft),
        Some(SCHEDULE_POPUP_CLOSE_FOCUS),
        true,
    );

    draw_toggle_row(
        canvas,
        &popup_context,
        &layout.enabled_row,
        "Enabled",
        "",
        draft.schedule.enabled,
        Action::Command(PageCommand::ToggleSelectedSchedule),
        SCHEDULE_ENABLED_FOCUS,
        true,
    );

    canvas.text_small(
        "Schedule name",
        layout.name_label,
        brush_ref(&canvas.brushes.muted),
    );
    let editing = context.shell.schedule_name_editing();
    let name_draft = context.shell.schedule_name_draft();
    let current_name = name_draft.as_deref().unwrap_or(&draft.schedule.name);
    let empty = current_name.trim().is_empty();
    let mut shown = current_name.to_string();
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
    canvas.fill_round(
        layout.name_field,
        RADIUS_CONTROL,
        brush_ref(&canvas.brushes.card_alt),
    );
    let border = if editing {
        brush_ref(&canvas.brushes.accent)
    } else if popup_context.hover == Some(Action::Command(PageCommand::BeginScheduleNameEdit)) {
        brush_ref(&canvas.brushes.border_strong)
    } else {
        brush_ref(&canvas.brushes.border)
    };
    canvas.stroke_round(
        layout.name_field,
        RADIUS_CONTROL,
        border,
        if editing { 2.0 } else { 1.0 },
    );
    let text_height = POPUP_LABEL_HEIGHT.min(height(layout.name_field).max(0.0));
    let text_top = layout.name_field.top + (height(layout.name_field) - text_height) / 2.0;
    let text_bounds = rect(
        layout.name_field.left + SPACE_3,
        text_top,
        (layout.name_field.right - SPACE_3).max(layout.name_field.left),
        text_top + text_height,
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
    if popup_context.focused == Some(SCHEDULE_NAME_FOCUS) {
        canvas.focus_ring(layout.name_field, RADIUS_CONTROL);
    }

    let validation_override = if editing { name_draft.as_deref() } else { None };
    let live_validation = schedule_validation_message(&draft.schedule, validation_override);
    match draft
        .error
        .as_ref()
        .map(|error| format!("Not saved: {error}"))
        .or_else(|| live_validation.map(|error| format!("Not ready: {error}")))
    {
        Some(message) => {
            canvas.text_caption(
                &charts::fit_text(&message, width(layout.validation), TYPE_CAPTION),
                layout.validation,
                brush_ref(&canvas.brushes.amber),
            );
        }
        None => {
            canvas.text_caption(
                &charts::fit_text(
                    "Valid and ready when enabled.",
                    width(layout.validation),
                    TYPE_CAPTION,
                ),
                layout.validation,
                brush_ref(&canvas.brushes.muted),
            );
        }
    }

    let hovered_trigger = (0..SCHEDULE_TRIGGER_LABELS.len()).find(|index| {
        popup_context.hover
            == Some(Action::Command(PageCommand::SetScheduleTriggerKind(
                *index == 0,
            )))
    });
    draw_segment_row(
        canvas,
        &popup_context,
        &layout.trigger_row,
        "Trigger type",
        &SCHEDULE_TRIGGER_LABELS,
        schedule_trigger_index(draft.schedule.trigger),
        hovered_trigger,
        &SCHEDULE_TRIGGER_FOCUS,
        "page-schedule-trigger",
    );
    if let Some(row) = &layout.time_row {
        let hovered_time = (0..SCHEDULE_TIME_LABELS.len()).find(|index| {
            popup_context.hover
                == Some(Action::Command(PageCommand::SetSelectedScheduleTrigger(
                    *index as u8,
                )))
        });
        draw_segment_row(
            canvas,
            &popup_context,
            row,
            "Time trigger",
            &SCHEDULE_TIME_LABELS,
            schedule_time_index(draft.schedule.trigger),
            hovered_time,
            &SCHEDULE_TIME_FOCUS,
            "page-schedule-time",
        );
    }
    if let Some(row) = &layout.value_row {
        let (label, value) = match draft.schedule.trigger {
            ScheduleTrigger::Interval { minutes } => ("Run every", format!("{minutes} min")),
            ScheduleTrigger::LowMemory { threshold_percent } => {
                ("Memory threshold", format!("{threshold_percent:.0}%"))
            }
            ScheduleTrigger::SignIn => ("Trigger value", "Not needed".to_string()),
        };
        draw_adjust_row(
            canvas,
            &popup_context,
            row,
            label,
            &value,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            SCHEDULE_VALUE_MINUS_FOCUS,
            SCHEDULE_VALUE_PLUS_FOCUS,
        );
    }
    let help_text = schedule_trigger_help(draft.schedule.trigger);
    draw_popup_help(canvas, layout.help, &help_text);
    draw_adjust_row(
        canvas,
        &popup_context,
        &layout.cooldown_row,
        "Cooldown",
        &format!("{} min", draft.schedule.cooldown_minutes),
        Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
        Action::Command(PageCommand::AdjustScheduleCooldown(5)),
        SCHEDULE_COOLDOWN_MINUS_FOCUS,
        SCHEDULE_COOLDOWN_PLUS_FOCUS,
    );
    canvas.text_small(
        "Operations",
        layout.operations_label,
        brush_ref(&canvas.brushes.ink),
    );
    for (index, row) in layout.operation_rows.iter().enumerate() {
        let Some(operation) = MemoryOperation::ALL.get(index).copied() else {
            continue;
        };
        let included = draft.schedule.operations.contains(&operation);
        let label = MemoryOperationCatalog::get_info(operation).display_name;
        draw_toggle_row(
            canvas,
            &popup_context,
            row,
            label,
            "",
            included,
            Action::Command(PageCommand::ToggleScheduleOperation(index)),
            SCHEDULE_OP_FOCUS[index],
            true,
        );
    }
    canvas.text_small(
        &charts::fit_text(
            "Protected processes for this schedule",
            width(layout.protected_label),
            TYPE_SMALL,
        ),
        layout.protected_label,
        brush_ref(&canvas.brushes.ink),
    );
    for (index, row) in layout.protected_rows.iter().enumerate() {
        let Some(candidate) = PROTECTED_PROCESS_CANDIDATES.get(index).copied() else {
            continue;
        };
        let protected = draft
            .schedule
            .protected_process_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(candidate));
        let label = format!("Protect {candidate}");
        draw_toggle_row(
            canvas,
            &popup_context,
            row,
            &label,
            "",
            protected,
            Action::Command(PageCommand::ToggleScheduleProtected(index)),
            SCHEDULE_PROTECTED_FOCUS[index],
            true,
        );
    }
    if let Some(disclosure) = layout.disclosure {
        draw_wrapped_caption(canvas, disclosure, SCHEDULE_DISCLOSURE, 3);
    }
    if width(layout.footer_note) > 0.0 {
        canvas.text_caption(
            &charts::fit_text("Not saved", width(layout.footer_note), TYPE_CAPTION),
            layout.footer_note,
            brush_ref(&canvas.brushes.amber),
        );
    }
    paint_popup_button(
        canvas,
        &popup_context,
        layout.discard,
        Icon::Cross,
        "Discard",
        ButtonKind::Secondary,
        Action::Command(PageCommand::DiscardScheduleDraft),
        Some(SCHEDULE_DISCARD_FOCUS),
    );
    paint_popup_button(
        canvas,
        &popup_context,
        layout.save,
        Icon::Save,
        if draft.original_index.is_some() {
            "Save"
        } else {
            "Add"
        },
        ButtonKind::Primary,
        Action::Command(PageCommand::SaveScheduleDraft),
        Some(SCHEDULE_SAVE_FOCUS),
    );
}

type PopupButtonColors = (Option<D2D1_COLOR_F>, D2D1_COLOR_F, Option<D2D1_COLOR_F>);

fn blend_popup_optional_color(
    from: Option<D2D1_COLOR_F>,
    to: Option<D2D1_COLOR_F>,
    progress: f32,
) -> Option<D2D1_COLOR_F> {
    match (from, to) {
        (Some(from), Some(to)) => Some(mix_color(from, to, progress)),
        (None, Some(_)) if progress <= 0.0 => None,
        (None, Some(to)) if progress >= 1.0 => Some(to),
        (None, Some(to)) => Some(D2D1_COLOR_F {
            a: progress.clamp(0.0, 1.0),
            ..to
        }),
        (Some(from), None) if progress <= 0.0 => Some(from),
        (Some(_), None) if progress >= 1.0 => None,
        (Some(from), None) => Some(D2D1_COLOR_F {
            a: (1.0 - progress).clamp(0.0, 1.0),
            ..from
        }),
        (None, None) => None,
    }
}

fn blend_popup_button_colors(
    from: PopupButtonColors,
    to: PopupButtonColors,
    progress: f32,
) -> PopupButtonColors {
    (
        blend_popup_optional_color(from.0, to.0, progress),
        mix_color(from.1, to.1, progress),
        blend_popup_optional_color(from.2, to.2, progress),
    )
}

fn popup_action_fade_key(prefix: &str, action: Action) -> motion::FadeKey {
    use std::fmt::Write as _;
    let mut key = motion::FadeKey::new();
    let _ = key.write_str(prefix);
    let _ = write!(key, "{action:?}");
    key
}

/// Paints a popup footer action with the shared button feedback, but sizes the
/// label box from a conservative text estimate plus slack so short labels such
/// as "Add" never wrap inside the narrow widget label box.
fn paint_popup_button(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    bounds: D2D_RECT_F,
    icon: Icon,
    label: &str,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let visual = button_visual(context, action, focus, true);
    let hover_target = if matches!(
        visual,
        ButtonVisual::Hover | ButtonVisual::Focused | ButtonVisual::Pressed
    ) {
        1.0
    } else {
        0.0
    };
    let press_target = if visual == ButtonVisual::Pressed {
        1.0
    } else {
        0.0
    };
    let hover_weight = context.motion.control_fade_key(
        popup_action_fade_key("hover:", action),
        hover_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let press_weight = context.motion.control_fade_key(
        popup_action_fade_key("press:", action),
        press_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let hover_visual = if visual == ButtonVisual::Focused {
        ButtonVisual::Focused
    } else {
        ButtonVisual::Hover
    };
    let rest = button_colors(canvas.tokens, kind, ButtonVisual::Rest);
    let hovered = button_colors(canvas.tokens, kind, hover_visual);
    let pressed = button_colors(canvas.tokens, kind, ButtonVisual::Pressed);
    let base = blend_popup_button_colors(rest, hovered, hover_weight);
    let colors = blend_popup_button_colors(base, pressed, press_weight);
    if let Some(fill) = colors.0 {
        if let Ok(brush) = canvas.brush(fill) {
            canvas.fill_round(bounds, RADIUS_CONTROL, brush_ref(&brush));
        }
    }
    if let Some(stroke) = colors.2 {
        if let Ok(brush) = canvas.brush(stroke) {
            canvas.stroke_round(bounds, RADIUS_CONTROL, brush_ref(&brush), 1.0);
        }
    }
    if let Ok(brush) = canvas.brush(colors.1) {
        let content_brush = brush_ref(&brush);
        let icon_size = POPUP_BUTTON_ICON.min(height(bounds) * 0.5).max(0.0);
        let text_width = popup_button_text_width(label);
        let total = icon_size + POPUP_BUTTON_ICON_GAP + text_width;
        let start = bounds.left + ((width(bounds) - total) * 0.5).max(0.0);
        let icon_bounds = rect(
            start,
            bounds.top + (height(bounds) - icon_size) / 2.0,
            start + icon_size,
            bounds.top + (height(bounds) + icon_size) / 2.0,
        );
        icons::draw(canvas, icon, icon_bounds, content_brush, 1.9);
        let label_center = start + icon_size + POPUP_BUTTON_ICON_GAP + text_width / 2.0;
        let label_half = popup_button_label_width(label) / 2.0;
        let label_bounds = rect(
            (label_center - label_half).max(bounds.left),
            bounds.top,
            (label_center + label_half).min(bounds.right),
            bounds.bottom,
        );
        canvas.text_centered(
            label,
            label_bounds,
            TYPE_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            content_brush,
        );
    }
    if focus.map_or(false, |id| Some(id) == context.focused) {
        canvas.focus_ring(bounds, RADIUS_CONTROL);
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
    command_hit(
        &mut hits,
        context,
        measured.schedules_add,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    for (index, row) in measured.schedule_rows.iter().enumerate() {
        add_hit(
            &mut hits,
            context,
            row.edit,
            Action::Command(PageCommand::EditSchedule(index)),
            None,
        );
        add_hit(
            &mut hits,
            context,
            row.remove,
            Action::Command(PageCommand::RemoveSchedule(index)),
            None,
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
        measured.schedules_card,
        |canvas, context| {
            draw_schedule_list_card(canvas, context, &measured, &schedules);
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
    }

    #[test]
    fn layout_fits_calendar_and_schedule_list_at_narrow_and_wide_widths() {
        let calendar = CalendarState::new(date(2026, 12, 20));
        for width_value in [426.0_f32, 720.0_f32] {
            let layout = layout_for(width_value, Some(&calendar), 3, 2, true, 2);
            assert_eq!(layout.calendar_cells.len(), 42);
            assert!(layout.calendar_card.right <= width_value + 0.001);
            assert!(layout.calendar_card.bottom < layout.selected_card.top);
            assert!(layout.selected_card.bottom < layout.upcoming_card.top);
            assert!(layout.upcoming_card.bottom < layout.schedules_card.top);
            assert!(layout.content_height > layout.schedules_card.bottom);

            assert_eq!(layout.selected_rows.len(), 3);
            assert!(layout.selected_note.is_some());
            assert_eq!(layout.upcoming_rows.len(), 2);
            assert!(layout.schedules_message.is_none());
            assert_eq!(layout.schedule_rows.len(), 2);

            let inner_left = 16.0;
            let inner_right = width_value - 16.0;
            for cell in &layout.calendar_cells {
                assert!(cell.bounds.left >= inner_left - 0.001);
                assert!(cell.bounds.right <= inner_right + 0.001);
                assert!(cell.bounds.top >= layout.calendar_weekday_headers[0].bottom);
                assert!(cell.bounds.top >= layout.calendar_legend.bottom - 0.001);
                assert!(cell.bounds.bottom <= layout.calendar_note.unwrap().top + 0.001);
            }
            assert!(layout.calendar_legend.top >= layout.calendar_card.top - 0.001);
            assert!(layout.calendar_subtitle.bottom <= layout.calendar_legend.top + 0.001);
            assert!(
                layout.calendar_legend.bottom <= layout.calendar_weekday_headers[0].top + 0.001
            );
            assert!(layout.calendar_note.unwrap().bottom < layout.calendar_card.bottom);
            for row in layout
                .selected_rows
                .iter()
                .chain(layout.upcoming_rows.iter())
            {
                assert!(row.left >= inner_left - 0.001);
                assert!(row.right <= inner_right + 0.001);
            }
            assert!(layout.schedules_title.right <= layout.schedules_add.left);
            assert!(layout.schedules_add.right <= inner_right + 0.001);
            for row in &layout.schedule_rows {
                assert!(row.row.left >= inner_left - 0.001);
                assert!(row.row.right <= inner_right + 0.001);
                assert!(row.row.bottom <= layout.schedules_card.bottom);
                assert!(row.name.right <= row.edit.left);
                assert!(row.edit.right <= row.remove.left);
                assert!(row.remove.right <= row.row.right + 0.001);
            }
        }
    }

    #[test]
    fn layout_and_copy_have_honest_empty_states() {
        let layout = layout_for(426.0, None, 0, 0, false, 0);
        assert!(layout.calendar_message.is_some());
        assert!(layout.calendar_cells.is_empty());
        assert!(layout.calendar_note.is_none());
        assert!(layout.selected_rows.is_empty());
        assert!(layout.selected_message.is_some());
        assert!(layout.upcoming_rows.is_empty());
        assert!(layout.upcoming_message.is_some());
        assert!(layout.schedules_message.is_some());
        assert!(layout.schedule_rows.is_empty());
        assert!(layout.content_height > layout.schedules_card.bottom);
        assert!(CALENDAR_UNAVAILABLE_MESSAGE.contains("local date is unavailable"));
        assert!(SELECTED_EMPTY_MESSAGE.contains("No runs recorded"));
        assert!(UPCOMING_EMPTY_MESSAGE.contains("No upcoming runs"));
        assert!(EDITOR_EMPTY_MESSAGE.contains("Add a schedule"));
        assert!(SCHEDULE_DISCLOSURE.contains("only while the cleaner is running"));
    }

    #[test]
    fn popup_layout_stays_inside_760x620_and_narrow_windows_without_overlaps() {
        for (window_width, window_height) in [
            (760.0_f32, 620.0_f32),
            (680.0, 600.0),
            (608.0, 496.0),
            (506.0, 413.0),
            (420.0, 620.0),
            (320.0, 620.0),
            (760.0, 480.0),
            (360.0, 480.0),
            (320.0, 480.0),
        ] {
            let window = rect(0.0, 0.0, window_width, window_height);
            for trigger in [
                interval(60),
                ScheduleTrigger::SignIn,
                ScheduleTrigger::LowMemory {
                    threshold_percent: 85.0,
                },
            ] {
                let layout = popup_layout(window, trigger);
                assert!(layout.bounds.left >= -0.001);
                assert!(layout.bounds.top >= -0.001);
                assert!(layout.bounds.right <= window_width + 0.001);
                assert!(layout.bounds.bottom <= window_height + 0.001);
                assert_eq!(layout.time_row.is_some(), schedule_has_time_row(trigger));
                assert_eq!(layout.value_row.is_some(), schedule_has_value_row(trigger));
                let controls = popup_controls(&layout);
                assert!(!controls.is_empty());
                for control in &controls {
                    let b = control.bounds;
                    assert!(b.right - b.left > 0.5);
                    assert!(b.bottom - b.top > 0.5);
                    assert!(b.left >= layout.bounds.left - 0.001);
                    assert!(b.top >= layout.bounds.top - 0.001);
                    assert!(b.right <= layout.bounds.right + 0.001);
                    assert!(b.bottom <= layout.bounds.bottom + 0.001);
                }
                for (index, first) in controls.iter().enumerate() {
                    for second in controls.iter().skip(index + 1) {
                        let overlap = first.bounds.left < second.bounds.right - 0.001
                            && second.bounds.left < first.bounds.right - 0.001
                            && first.bounds.top < second.bounds.bottom - 0.001
                            && second.bounds.top < first.bounds.bottom - 0.001;
                        assert!(
                            !overlap,
                            "popup controls overlap at {window_width}x{window_height}: {:?} and {:?}",
                            first.bounds, second.bounds
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn popup_backdrop_blocks_page_and_controls_hit_their_actions() {
        let window = rect(0.0, 0.0, 760.0, 620.0);
        let layout = popup_layout(window, interval(60));
        let controls = popup_controls(&layout);
        let save = controls
            .iter()
            .find(|control| control.focus == SCHEDULE_SAVE_FOCUS)
            .expect("save control");
        assert_eq!(
            popup_hit(&layout, save.bounds.left + 2.0, save.bounds.top + 2.0),
            SchedulePopupHit::Control {
                action: Action::Command(PageCommand::SaveScheduleDraft),
                focus: SCHEDULE_SAVE_FOCUS,
            }
        );
        let discard = controls
            .iter()
            .find(|control| control.focus == SCHEDULE_DISCARD_FOCUS)
            .expect("discard control");
        assert_eq!(
            popup_hit(&layout, discard.bounds.left + 2.0, discard.bounds.top + 2.0),
            SchedulePopupHit::Control {
                action: Action::Command(PageCommand::DiscardScheduleDraft),
                focus: SCHEDULE_DISCARD_FOCUS,
            }
        );
        let name = controls
            .iter()
            .find(|control| control.focus == SCHEDULE_NAME_FOCUS)
            .expect("name control");
        assert_eq!(
            popup_hit(&layout, name.bounds.left + 2.0, name.bounds.top + 2.0),
            SchedulePopupHit::Control {
                action: Action::Command(PageCommand::BeginScheduleNameEdit),
                focus: SCHEDULE_NAME_FOCUS,
            }
        );
        assert_eq!(
            popup_hit(&layout, layout.bounds.left + 4.0, layout.bounds.top + 4.0),
            SchedulePopupHit::Card
        );
        assert_eq!(popup_hit(&layout, 1.0, 1.0), SchedulePopupHit::Backdrop);
    }

    #[test]
    fn popup_focus_order_traps_controls_for_each_trigger_shape() {
        for trigger in [
            interval(60),
            ScheduleTrigger::SignIn,
            ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
        ] {
            let order = popup_focus_order(trigger);
            assert!(order.contains(&SCHEDULE_NAME_FOCUS));
            assert!(order.contains(&SCHEDULE_SAVE_FOCUS));
            assert!(order.contains(&SCHEDULE_DISCARD_FOCUS));
            assert!(order.contains(&SCHEDULE_POPUP_CLOSE_FOCUS));
            assert_eq!(
                order.contains(&SCHEDULE_TIME_FOCUS[0]),
                schedule_has_time_row(trigger)
            );
            assert_eq!(
                order.contains(&SCHEDULE_VALUE_MINUS_FOCUS),
                schedule_has_value_row(trigger)
            );
            assert_eq!(
                popup_focus_by_id("page-schedule-popup-save"),
                Some(SCHEDULE_SAVE_FOCUS)
            );
            assert_eq!(
                popup_focus_command(SCHEDULE_ENABLED_FOCUS),
                Some(PageCommand::ToggleSelectedSchedule)
            );
            assert_eq!(popup_focus_command(SCHEDULE_SAVE_FOCUS), None);
        }
    }

    fn popup_in(bounds: D2D_RECT_F, outer: D2D_RECT_F) -> bool {
        bounds.left >= outer.left - 0.001
            && bounds.top >= outer.top - 0.001
            && bounds.right <= outer.right + 0.001
            && bounds.bottom <= outer.bottom + 0.001
    }

    fn popup_overlap(a: D2D_RECT_F, b: D2D_RECT_F) -> bool {
        a.left < b.right - 0.001
            && b.left < a.right - 0.001
            && a.top < b.bottom - 0.001
            && b.top < a.bottom - 0.001
    }

    fn popup_leaf_rects(layout: &SchedulePopupLayout) -> Vec<(String, D2D_RECT_F)> {
        let mut rects = vec![
            ("title".to_string(), layout.title),
            ("subtitle".to_string(), layout.subtitle),
            ("close".to_string(), layout.close),
            ("enabled label".to_string(), layout.enabled_row.label),
            ("enabled toggle".to_string(), layout.enabled_row.toggle),
            ("name label".to_string(), layout.name_label),
            ("name field".to_string(), layout.name_field),
            ("validation".to_string(), layout.validation),
            ("trigger label".to_string(), layout.trigger_row.label),
            ("trigger control".to_string(), layout.trigger_row.control),
            ("help".to_string(), layout.help),
            ("cooldown label".to_string(), layout.cooldown_row.label),
            ("cooldown value".to_string(), layout.cooldown_row.value),
            ("cooldown minus".to_string(), layout.cooldown_row.minus),
            ("cooldown plus".to_string(), layout.cooldown_row.plus),
            ("operations label".to_string(), layout.operations_label),
            ("protected label".to_string(), layout.protected_label),
            ("footer note".to_string(), layout.footer_note),
            ("discard".to_string(), layout.discard),
            ("save".to_string(), layout.save),
        ];
        if let Some(disclosure) = layout.disclosure {
            rects.push(("disclosure".to_string(), disclosure));
        }
        if let Some(chip) = layout.draft_chip {
            rects.push(("draft chip".to_string(), chip));
        }
        if let Some(row) = layout.time_row {
            rects.push(("time label".to_string(), row.label));
            rects.push(("time control".to_string(), row.control));
        }
        if let Some(row) = layout.value_row {
            rects.push(("value label".to_string(), row.label));
            rects.push(("value".to_string(), row.value));
            rects.push(("value minus".to_string(), row.minus));
            rects.push(("value plus".to_string(), row.plus));
        }
        for (index, row) in layout.operation_rows.iter().enumerate() {
            rects.push((format!("operation {index} label"), row.label));
            rects.push((format!("operation {index} toggle"), row.toggle));
        }
        for (index, row) in layout.protected_rows.iter().enumerate() {
            rects.push((format!("protected {index} label"), row.label));
            rects.push((format!("protected {index} toggle"), row.toggle));
        }
        rects
    }

    fn assert_popup_toggle_rows_sane(
        rows: &[ScheduleToggleRowLayout],
        bounds: D2D_RECT_F,
        group: &str,
    ) {
        for (index, row) in rows.iter().enumerate() {
            assert!(
                row.row.right - row.row.left > 0.5 && row.row.bottom - row.row.top > 0.5,
                "{group} {index} row has empty bounds"
            );
            assert!(
                popup_in(row.row, bounds),
                "{group} {index} row outside card"
            );
            assert!(
                popup_in(row.label, row.row),
                "{group} {index} label outside row"
            );
            assert!(
                popup_in(row.toggle, row.row),
                "{group} {index} toggle outside row"
            );
            assert!(
                row.label.right - row.label.left > 0.5 && row.label.bottom - row.label.top > 0.5,
                "{group} {index} label has empty bounds"
            );
            assert!(
                row.toggle.right - row.toggle.left > 0.5
                    && row.toggle.bottom - row.toggle.top > 0.5,
                "{group} {index} toggle has empty bounds"
            );
            assert!(
                row.label.right <= row.toggle.left + 0.001,
                "{group} {index} label overlaps toggle"
            );
        }
    }

    fn assert_popup_adjust_row_sane(row: &ScheduleAdjustRowLayout, bounds: D2D_RECT_F, name: &str) {
        assert!(row.row.right - row.row.left > 0.5, "{name} row empty");
        assert!(row.row.bottom - row.row.top > 0.5, "{name} row empty");
        assert!(popup_in(row.row, bounds), "{name} row outside card");
        let parts = [
            ("label", row.label),
            ("value", row.value),
            ("minus", row.minus),
            ("plus", row.plus),
        ];
        for &(part, rect) in &parts {
            assert!(
                rect.right - rect.left > 0.5 && rect.bottom - rect.top > 0.5,
                "{name} {part} has empty bounds"
            );
            assert!(popup_in(rect, row.row), "{name} {part} outside adjust row");
            assert!(popup_in(rect, bounds), "{name} {part} outside card");
        }
        for (index, (first_name, first)) in parts.iter().enumerate() {
            for (second_name, second) in parts.iter().skip(index + 1) {
                assert!(
                    !popup_overlap(*first, *second),
                    "{name} {first_name} overlaps {second_name}"
                );
            }
        }
    }

    fn assert_popup_geometry_sane(window: D2D_RECT_F, trigger: ScheduleTrigger) {
        let layout = popup_layout(window, trigger);
        let label = format!("{}x{} {:?}", width(window), height(window), trigger);
        assert!(width(layout.bounds) > 0.5, "{label}: empty card width");
        assert!(height(layout.bounds) > 0.5, "{label}: empty card height");
        assert!(
            popup_in(layout.bounds, window),
            "{label}: card outside window"
        );
        let leaves = popup_leaf_rects(&layout);
        for (name, rect) in &leaves {
            assert!(
                rect.right - rect.left > 0.5 && rect.bottom - rect.top > 0.5,
                "{label}: {name} has empty bounds"
            );
            assert!(
                popup_in(*rect, layout.bounds),
                "{label}: {name} outside card"
            );
        }
        for (index, (first_name, first)) in leaves.iter().enumerate() {
            for (second_name, second) in leaves.iter().skip(index + 1) {
                assert!(
                    !popup_overlap(*first, *second),
                    "{label}: {first_name} overlaps {second_name}"
                );
            }
        }
        assert_popup_toggle_rows_sane(
            std::slice::from_ref(&layout.enabled_row),
            layout.bounds,
            "enabled",
        );
        assert_popup_toggle_rows_sane(&layout.operation_rows, layout.bounds, "operation");
        assert_popup_toggle_rows_sane(&layout.protected_rows, layout.bounds, "protected");
        assert_popup_adjust_row_sane(&layout.cooldown_row, layout.bounds, "cooldown");
        if let Some(row) = &layout.value_row {
            assert_popup_adjust_row_sane(row, layout.bounds, "value");
        }
        for (name, row) in [("trigger", &layout.trigger_row)]
            .into_iter()
            .chain(layout.time_row.as_ref().map(|row| ("time", row)))
        {
            assert!(popup_in(row.label, layout.bounds), "{label}: {name} label");
            assert!(
                popup_in(row.control, layout.bounds),
                "{label}: {name} control"
            );
            assert!(
                row.label.bottom <= row.control.top + 0.001,
                "{label}: {name} label overlaps control"
            );
        }
        assert!(
            layout.title.bottom <= layout.subtitle.top + 0.001,
            "{label}: title overlaps subtitle"
        );
        match layout.draft_chip {
            Some(chip) => {
                assert!(popup_in(chip, layout.bounds), "{label}: chip outside card");
                assert!(
                    layout.title.right <= chip.left + 0.001,
                    "{label}: title overlaps chip"
                );
                assert!(
                    chip.right <= layout.close.left + 0.001,
                    "{label}: chip overlaps close"
                );
            }
            None => assert!(
                layout.title.right <= layout.close.left + 0.001,
                "{label}: title overlaps close"
            ),
        }
        assert!(
            layout.subtitle.bottom
                <= layout.enabled_row.row.top.min(layout.cooldown_row.row.top) + 0.001,
            "{label}: subtitle overlaps columns"
        );
        assert!(
            layout.content_bottom <= layout.discard.top.min(layout.save.top) + 0.001,
            "{label}: content overlaps footer"
        );
        if let Some(disclosure) = layout.disclosure {
            assert!(
                layout.content_bottom <= disclosure.top + 0.001,
                "{label}: disclosure overlaps content"
            );
            let footer_top = layout
                .discard
                .top
                .min(layout.save.top)
                .min(layout.footer_note.top);
            assert!(
                disclosure.bottom <= footer_top + 0.001,
                "{label}: disclosure overlaps footer"
            );
            let lines = wrapped_caption_lines(SCHEDULE_DISCLOSURE, width(disclosure), 3);
            assert_eq!(
                lines.join(" "),
                SCHEDULE_DISCLOSURE,
                "{label}: disclosure text was clipped"
            );
            for line in &lines {
                assert_eq!(
                    charts::fit_text(line, width(disclosure), TYPE_CAPTION),
                    *line,
                    "{label}: disclosure line {line:?} did not fit"
                );
            }
        }
        assert!(
            layout.discard.right <= layout.save.left + 0.001,
            "{label}: discard overlaps save"
        );
        assert!(!popup_overlap(layout.discard, layout.save));
        assert!(!popup_overlap(layout.footer_note, layout.discard));
        assert!(!popup_overlap(layout.footer_note, layout.save));
        assert!(
            layout.footer_note.bottom <= layout.bounds.bottom + 0.001
                && layout.discard.bottom <= layout.bounds.bottom + 0.001
                && layout.save.bottom <= layout.bounds.bottom + 0.001,
            "{label}: footer outside card"
        );
    }

    #[test]
    fn popup_layout_keeps_all_visible_parts_separate_and_inside_card() {
        for (window_width, window_height) in [
            (760.0_f32, 620.0_f32),
            (680.0, 600.0),
            (608.0, 496.0),
            (506.0, 413.0),
            (420.0, 620.0),
            (320.0, 620.0),
            (760.0, 480.0),
            (360.0, 480.0),
            (320.0, 480.0),
        ] {
            let window = rect(0.0, 0.0, window_width, window_height);
            for trigger in [
                interval(60),
                ScheduleTrigger::SignIn,
                ScheduleTrigger::LowMemory {
                    threshold_percent: 85.0,
                },
            ] {
                assert_popup_geometry_sane(window, trigger);
            }
        }
    }

    #[test]
    fn popup_comfortable_layout_spaces_labels_controls_and_full_width_lists() {
        let window = rect(0.0, 0.0, 760.0, 620.0);
        let layout = popup_layout(window, interval(60));
        assert!(layout.draft_chip.is_some());
        assert!(width(layout.bounds) <= POPUP_MAX_WIDTH + 0.001);
        assert!(width(layout.bounds) >= 680.0);

        assert!(layout.enabled_row.row.bottom + 8.0 <= layout.name_label.top);
        assert!(layout.name_label.bottom + 4.0 <= layout.name_field.top);
        assert!(layout.name_field.bottom + 4.0 <= layout.validation.top);
        assert!(layout.validation.bottom + 8.0 <= layout.trigger_row.label.top);
        assert!(layout.trigger_row.label.bottom + 4.0 <= layout.trigger_row.control.top);
        let time_row = layout.time_row.expect("interval time row");
        assert!(layout.trigger_row.control.bottom + 8.0 <= time_row.label.top);
        assert!(time_row.label.bottom + 4.0 <= time_row.control.top);
        let value_row = layout.value_row.expect("interval value row");
        assert!(time_row.control.bottom + 8.0 <= value_row.row.top);
        assert!(value_row.row.bottom + 4.0 <= layout.help.top);
        assert!(layout.cooldown_row.row.bottom + 8.0 <= layout.operations_label.top);
        assert!(layout.operations_label.bottom + 4.0 <= layout.operation_rows[0].row.top);
        assert!(layout.operation_rows[7].row.bottom + 8.0 <= layout.protected_label.top);
        assert!(layout.protected_label.bottom + 4.0 <= layout.protected_rows[0].row.top);
        assert!(layout.title.bottom + 2.0 <= layout.subtitle.top);
        assert!(layout.subtitle.bottom + 8.0 <= layout.enabled_row.row.top);
        assert!(layout.content_bottom + 8.0 <= layout.discard.top);

        let left_right = [
            layout.enabled_row.row.right,
            layout.name_field.right,
            layout.trigger_row.control.right,
            time_row.control.right,
            value_row.row.right,
            layout.help.right,
        ]
        .into_iter()
        .fold(f32::NEG_INFINITY, f32::max);
        let right_left = [
            layout.cooldown_row.row.left,
            layout.operations_label.left,
            layout.protected_label.left,
            layout.operation_rows[0].row.left,
            layout.protected_rows[0].row.left,
        ]
        .into_iter()
        .fold(f32::INFINITY, f32::min);
        assert!(left_right + 8.0 <= right_left);

        for (index, row) in layout.operation_rows.iter().enumerate() {
            let name = MemoryOperationCatalog::get_info(MemoryOperation::ALL[index]).display_name;
            assert_eq!(
                charts::fit_text(name, width(row.label), TYPE_SMALL),
                name,
                "operation {index} label should not truncate"
            );
            assert!(
                row.row.left >= layout.cooldown_row.row.left - 0.001
                    && row.row.right <= layout.bounds.right + 0.001
            );
        }
        for (index, row) in layout.protected_rows.iter().enumerate() {
            let name = format!("Protect {}", PROTECTED_PROCESS_CANDIDATES[index]);
            assert_eq!(
                charts::fit_text(&name, width(row.label), TYPE_SMALL),
                name,
                "protected process {index} label should not truncate"
            );
            assert!(
                row.row.left >= layout.cooldown_row.row.left - 0.001
                    && row.row.right <= layout.bounds.right + 0.001
            );
        }
        let segment_fits = |control: D2D_RECT_F, labels: &[&str]| {
            for (index, label) in labels.iter().enumerate() {
                let slot = segment_rect(control, index, labels.len()).expect("segment slot");
                let text_area = inset(slot, SPACE_2, 0.0);
                assert_eq!(
                    charts::fit_text(label, width(text_area), TYPE_SMALL),
                    *label,
                    "segment label {label} should not wrap"
                );
            }
        };
        segment_fits(layout.trigger_row.control, &SCHEDULE_TRIGGER_LABELS);
        segment_fits(time_row.control, &SCHEDULE_TIME_LABELS);
        assert_eq!(
            charts::fit_text("Run every", width(value_row.label), TYPE_SMALL),
            "Run every"
        );
        assert_eq!(
            charts::fit_text("Cooldown", width(layout.cooldown_row.label), TYPE_SMALL),
            "Cooldown"
        );

        let low_memory = popup_layout(
            window,
            ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
        );
        let memory_value = low_memory.value_row.expect("memory value row");
        assert_eq!(
            charts::fit_text("Memory threshold", width(memory_value.label), TYPE_SMALL),
            "Memory threshold"
        );
        let sign_in = popup_layout(window, ScheduleTrigger::SignIn);
        assert!(sign_in.time_row.is_some());
        assert!(sign_in.value_row.is_none());
    }

    #[test]
    fn popup_trigger_help_fits_every_popup_size() {
        let triggers = [
            ScheduleTrigger::SignIn,
            ScheduleTrigger::Interval { minutes: 60 },
            ScheduleTrigger::Interval { minutes: 1440 },
            ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
            ScheduleTrigger::LowMemory {
                threshold_percent: 100.0,
            },
        ];
        for (window_width, window_height) in [
            (760.0_f32, 620.0_f32),
            (680.0, 600.0),
            (608.0, 496.0),
            (506.0, 413.0),
            (420.0, 620.0),
            (360.0, 480.0),
            (320.0, 620.0),
            (320.0, 480.0),
        ] {
            for trigger in triggers {
                let layout = popup_layout(rect(0.0, 0.0, window_width, window_height), trigger);
                let help = schedule_trigger_help(trigger);
                assert!(
                    help.contains("while the app is running"),
                    "{help:?} must state that the schedule runs only while the app is running"
                );
                let lines = popup_help_lines(&help, width(layout.help));
                assert!(!lines.is_empty());
                assert_eq!(
                    lines.join(" "),
                    help,
                    "{help:?} was clipped at {window_width}x{window_height}"
                );
                let expected_help_height = lines.len() as f32 * POPUP_HELPER_HEIGHT;
                assert!(
                    (height(layout.help) - expected_help_height).abs() <= 0.001,
                    "{help:?} help height must fit its wrapped lines at {window_width}x{window_height}"
                );
                for line in &lines {
                    assert_eq!(
                        charts::fit_text(line, width(layout.help), TYPE_CAPTION),
                        *line,
                        "{help:?} line {line:?} did not fit at {window_width}x{window_height}"
                    );
                }
            }
        }
    }

    #[test]
    fn popup_help_and_disclosure_state_that_monitoring_runs_only_while_running() {
        let window = rect(0.0, 0.0, 760.0, 620.0);
        for trigger in [
            interval(60),
            ScheduleTrigger::SignIn,
            ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
        ] {
            let layout = popup_layout(window, trigger);
            let help = schedule_trigger_help(trigger);
            assert!(help.contains("while the app is running"));
            assert_eq!(popup_help_lines(&help, width(layout.help)).join(" "), help);
            let disclosure = layout.disclosure.expect("disclosure at 760x620");
            assert!(width(disclosure) > 0.0 && height(disclosure) > 0.0);
            assert!(SCHEDULE_DISCLOSURE.contains("only while the cleaner is running"));
            let lines = wrapped_caption_lines(SCHEDULE_DISCLOSURE, width(disclosure), 3);
            assert_eq!(lines.join(" "), SCHEDULE_DISCLOSURE);
            for line in &lines {
                assert_eq!(
                    charts::fit_text(line, width(disclosure), TYPE_CAPTION),
                    *line
                );
            }
        }
        let tight = popup_layout(rect(0.0, 0.0, 320.0, 480.0), interval(60));
        assert!(tight.disclosure.is_none());
        assert!(schedule_trigger_help(interval(60)).contains("while the app is running"));
    }

    #[test]
    fn calendar_legend_sits_above_grid_and_is_visible_without_scrolling_at_760x620() {
        let calendar = CalendarState::new(date(2026, 12, 20));
        for collapsed in [false, true] {
            let shell = crate::ui::shell_layout(760.0, 620.0, collapsed);
            let viewport = crate::ui::content_viewport(&shell);
            let content_width = crate::ui::pages::page_content_width(viewport);
            let layout = layout_for(content_width, Some(&calendar), 0, 0, false, 0);
            assert!(layout.calendar_subtitle.bottom <= layout.calendar_legend.top + 0.001);
            assert!(
                layout.calendar_legend.bottom <= layout.calendar_weekday_headers[0].top + 0.001
            );
            assert!(
                layout.calendar_weekday_headers[0].bottom
                    <= layout.calendar_cells[0].bounds.top + 0.001
            );
            assert!(layout
                .calendar_cells
                .iter()
                .all(|cell| cell.bounds.top >= layout.calendar_legend.bottom - 0.001));
            assert!(
                layout.calendar_legend.top >= 0.0
                    && layout.calendar_legend.bottom <= height(viewport) + 0.001,
                "calendar legend must be visible without scrolling at 760x620"
            );
        }
    }

    #[test]
    fn popup_buttons_fit_full_add_save_and_discard_labels() {
        for (window_width, window_height) in [
            (760.0_f32, 620.0_f32),
            (680.0, 600.0),
            (608.0, 496.0),
            (506.0, 413.0),
            (760.0, 480.0),
            (360.0, 480.0),
            (320.0, 620.0),
        ] {
            let window = rect(0.0, 0.0, window_width, window_height);
            for trigger in [
                interval(60),
                ScheduleTrigger::SignIn,
                ScheduleTrigger::LowMemory {
                    threshold_percent: 85.0,
                },
            ] {
                let layout = popup_layout(window, trigger);
                assert!(width(layout.save) >= POPUP_SAVE_WIDTH - 0.001);
                assert!(width(layout.discard) >= POPUP_DISCARD_WIDTH - 0.001);
                for (bounds, label) in [
                    (layout.save, "Add"),
                    (layout.save, "Save"),
                    (layout.discard, "Discard"),
                ] {
                    assert!(
                        width(bounds) >= popup_button_required_width(label),
                        "{label} button too narrow at {window_width}x{window_height}"
                    );
                    assert!(
                        height(bounds) >= 26.0,
                        "{label} button too short at {window_width}x{window_height}"
                    );
                    assert_eq!(
                        charts::fit_text(label, popup_button_label_width(label), TYPE_BODY),
                        label,
                        "{label} label must fit its paint box without wrapping"
                    );
                }
            }
        }
    }

    #[test]
    fn popup_hits_land_on_every_control_card_and_backdrop() {
        for (window_width, window_height) in [
            (760.0_f32, 620.0_f32),
            (506.0, 413.0),
            (360.0, 480.0),
            (320.0, 620.0),
        ] {
            let window = rect(0.0, 0.0, window_width, window_height);
            for trigger in [
                interval(60),
                ScheduleTrigger::SignIn,
                ScheduleTrigger::LowMemory {
                    threshold_percent: 85.0,
                },
            ] {
                let layout = popup_layout(window, trigger);
                for control in popup_controls(&layout) {
                    let center_x = (control.bounds.left + control.bounds.right) / 2.0;
                    let center_y = (control.bounds.top + control.bounds.bottom) / 2.0;
                    assert_eq!(
                        popup_hit(&layout, center_x, center_y),
                        SchedulePopupHit::Control {
                            action: control.action,
                            focus: control.focus,
                        },
                        "hit for {:?} at {window_width}x{window_height}",
                        control.focus
                    );
                }
                assert_eq!(
                    popup_hit(&layout, layout.bounds.left + 2.0, layout.bounds.top + 2.0),
                    SchedulePopupHit::Card
                );
                assert_eq!(popup_hit(&layout, 0.5, 0.5), SchedulePopupHit::Backdrop);
            }
        }
    }

    #[test]
    fn popup_focus_order_is_complete_and_unique_for_every_trigger() {
        let window = rect(0.0, 0.0, 760.0, 620.0);
        for trigger in [
            interval(60),
            ScheduleTrigger::SignIn,
            ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
        ] {
            let layout = popup_layout(window, trigger);
            let controls = popup_controls(&layout);
            let order = popup_focus_order(trigger);
            assert_eq!(order.len(), controls.len());
            let mut seen = Vec::new();
            for focus in &order {
                assert!(
                    !seen.contains(focus),
                    "duplicate focus target {:?} in popup order",
                    focus
                );
                seen.push(*focus);
            }
            for control in &controls {
                assert!(
                    order.contains(&control.focus),
                    "control {:?} missing from popup focus order",
                    control.focus
                );
                assert_eq!(
                    popup_focus_by_id(control.focus.as_str()),
                    Some(control.focus)
                );
            }
        }
    }

    #[test]
    fn calendar_dots_stay_inside_day_cells_without_overlap() {
        for cell_width in [18.0_f32, 23.0, 44.0, 70.0] {
            let bounds = rect(10.0, 20.0, 10.0 + cell_width, 60.0);
            let centers = calendar_dot_centers(bounds, 5);
            assert!(centers.len() <= CALENDAR_MAX_DOTS);
            for &(cx, cy) in &centers {
                assert!(cx - CALENDAR_DOT_RADIUS >= bounds.left - 0.001);
                assert!(cx + CALENDAR_DOT_RADIUS <= bounds.right + 0.001);
                assert!(cy - CALENDAR_DOT_RADIUS >= bounds.top - 0.001);
                assert!(cy + CALENDAR_DOT_RADIUS <= bounds.bottom + 0.001);
            }
            for pair in centers.windows(2) {
                let distance = (pair[1].0 - pair[0].0).abs();
                assert!(distance >= CALENDAR_DOT_RADIUS * 2.0 - 0.001);
            }
        }
        assert!(calendar_dot_centers(rect(0.0, 0.0, 4.0, 40.0), 5).is_empty());
        assert!(calendar_dot_centers(rect(0.0, 0.0, 44.0, 40.0), 0).is_empty());
    }

    #[test]
    fn selected_run_bar_fraction_and_bounds_are_bounded() {
        assert_eq!(run_duration_fraction(0, 0), 0.0);
        assert_eq!(run_duration_fraction(500, 1_000), 0.5);
        assert_eq!(run_duration_fraction(5_000, 1_000), 1.0);
        for row_width in [120.0_f32, 240.0, 472.0] {
            let row = rect(16.0, 100.0, 16.0 + row_width, 100.0 + SELECTED_ROW_HEIGHT);
            let bar = selected_run_bar_bounds(row);
            assert!(bar.left >= row.left - 0.001);
            assert!(bar.right <= row.right + 0.001);
            assert!(bar.top >= row.top - 0.001);
            assert!(bar.bottom <= row.bottom + 0.001);
            assert!(bar.bottom > bar.top);
        }
    }

    #[test]
    fn selected_rows_stay_inside_selected_card_without_overlap() {
        let calendar = CalendarState::new(date(2026, 12, 20));
        for width_value in [426.0_f32, 720.0_f32] {
            let layout = layout_for(width_value, Some(&calendar), 4, 2, true, 1);
            let mut previous_bottom = layout.selected_subtitle.bottom;
            if let Some(note) = layout.selected_note {
                previous_bottom = note.bottom;
            }
            for row in &layout.selected_rows {
                assert!(row.top >= previous_bottom - 0.001);
                assert!(row.bottom <= layout.selected_card.bottom + 0.001);
                let bar = selected_run_bar_bounds(*row);
                assert!(bar.top >= row.top && bar.bottom <= row.bottom);
                previous_bottom = row.bottom;
            }
        }
    }
}
