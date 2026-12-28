//! About page: a readable guide to every feature, storage rule and limit.
//!
//! The page is text-only and has no controls. All copy is wrapped to the
//! available card width during layout so the same measured geometry drives
//! both painting and the layout tests; nothing is truncated or clipped at the
//! minimum window width.

use norlith_core::chart::Point;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::state::{PageCommand, UpdateStatus};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::Icon;
use crate::ui::tokens::{SPACE_2, SPACE_4, TYPE_BODY, TYPE_CAPTION};
use crate::ui::widgets::{brush_ref, height, rect, width, ButtonKind, Canvas};

use super::{
    clip_rect, command_hit, draw_card_title, draw_command_button_icon, draw_page_heading,
    page_header_layout, screen_rect, with_card_entrance, Action, HitRegion, PageContext,
    PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

/// Focus id of the Check for updates button on About.
pub const CHECK_UPDATES_FOCUS: FocusId = FocusId::new("about-check-updates");
/// Focus id of the manual release-page fallback button on About.
pub const OPEN_RELEASE_FOCUS: FocusId = FocusId::new("about-open-release");
/// Focus id of the authenticated update download button on About.
pub const DOWNLOAD_UPDATE_FOCUS: FocusId = FocusId::new("about-download-update");
/// Focus id of the install-and-restart button on About.
pub const INSTALL_UPDATE_FOCUS: FocusId = FocusId::new("about-install-update");
/// Focus id of the boot-recorder maintenance button shown when in-app updates
/// are blocked by the optional recorder registration.
pub const RECORDER_MAINTENANCE_FOCUS: FocusId = FocusId::new("about-recorder-maintenance");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateAction {
    Download { enabled: bool },
    Install { enabled: bool },
    Maintenance,
}

fn update_action(status: &UpdateStatus, blocker: Option<&str>) -> Option<UpdateAction> {
    match status {
        UpdateStatus::Checked(norlith_core::update::UpdateCheck::NewerAvailable { .. }) => {
            if blocker.is_some() {
                Some(UpdateAction::Maintenance)
            } else {
                Some(UpdateAction::Download { enabled: true })
            }
        }
        UpdateStatus::Downloading(_) => Some(UpdateAction::Download { enabled: false }),
        UpdateStatus::ReadyToInstall(_) => {
            if blocker.is_some() {
                Some(UpdateAction::Maintenance)
            } else {
                Some(UpdateAction::Install { enabled: true })
            }
        }
        UpdateStatus::Installing(_) => Some(UpdateAction::Install { enabled: false }),
        _ => None,
    }
}

/// Middle button on the Updates card: a download/install action when one
/// applies, otherwise Recorder maintenance while the recorder gate is active.
fn update_middle_action(status: &UpdateStatus, blocker: Option<&str>) -> Option<UpdateAction> {
    update_action(status, blocker).or_else(|| blocker.map(|_| UpdateAction::Maintenance))
}
const UPDATE_BUTTON_HEIGHT: f32 = 36.0;

const TWO_COLUMN_MIN_WIDTH: f32 = 640.0;
const CARD_GAP: f32 = SPACE_4;
const CARD_PADDING: f32 = SPACE_4;
const TITLE_HEIGHT: f32 = 22.0;
const TITLE_BODY_GAP: f32 = SPACE_2;
const BULLET_INDENT: f32 = 14.0;
const BODY_LINE_HEIGHT: f32 = 21.0;
const NOTE_LINE_HEIGHT: f32 = 17.0;
const ENTRY_GAP: f32 = 6.0;
/// Conservative average glyph width as a fraction of the font size, so wrapped
/// lines stay inside their bounds with Segoe UI at every supported width.
const CHAR_WIDTH_FACTOR: f32 = 0.60;

const LEAD_TITLE: &str = "What Norlith Cleaner is";
const VERSION_NOTE: &str = concat!("Norlith Cleaner version ", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy)]
enum EntrySpec {
    Paragraph(&'static str),
    Bullet(&'static str),
    /// A one-line entry label whose explanation appears on hover.
    Described {
        label: &'static str,
        detail: &'static str,
    },
    Note(&'static str),
}

struct SectionSpec {
    icon: Icon,
    title: &'static str,
    entries: &'static [EntrySpec],
}

const LEAD_ENTRIES: &[EntrySpec] = &[
    EntrySpec::Paragraph(
        "Norlith Cleaner is a local Windows 11 memory and system monitor with a floating edge rail. It shows live readings from this PC, explains what each page and control does, and never fills a gap with invented numbers: when a reading is unavailable, the page says so and names the reason.",
    ),
    EntrySpec::Paragraph(
        "Everything runs on this PC. There is no account, no cloud sync and no remote service behind these pages. Use this page as the reference for the rest of the app.",
    ),
    EntrySpec::Note(VERSION_NOTE),
];

static SECTIONS: [SectionSpec; 10] = [
    SectionSpec {
        icon: Icon::Overview,
        title: "Monitor pages",
        entries: &[
            EntrySpec::Paragraph(
                "Monitor pages share live readings, time-range and chart presentation controls, and honest unavailable states.",
            ),
            EntrySpec::Described {
                label: "Overview",
                detail: "The live summary for the whole PC: headline readings, charts and the top processes. Summary cards open their own pages.",
            },
            EntrySpec::Described {
                label: "CPU",
                detail: "Total processor activity and per-core readings.",
            },
            EntrySpec::Described {
                label: "Memory",
                detail: "Physical and committed memory, how memory is used, and the top memory processes.",
            },
            EntrySpec::Described {
                label: "GPU and devices",
                detail: "Graphics adapters, engines, video memory and processes, where Windows reports them.",
            },
            EntrySpec::Described {
                label: "NPU",
                detail: "A separate page for neural unit activity and dedicated or shared memory when Windows exposes a neural engine; it never counts as GPU activity.",
            },
            EntrySpec::Described {
                label: "Storage",
                detail: "Physical disks and volumes, capacity, live read and write activity, and drive health when Windows exposes it.",
            },
            EntrySpec::Described {
                label: "Battery",
                detail: "Power state, charge, charging rate, estimated time remaining, and design versus full-charge capacity when firmware reports it.",
            },
            EntrySpec::Described {
                label: "Network",
                detail: "Adapters, link speed, live receive and send rates, and totals since the app started.",
            },
            EntrySpec::Note(
                "Charts never draw a trend from a single sample: ranges without history say why they are empty.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Rail,
        title: "Rail and activator",
        entries: &[
            EntrySpec::Paragraph(
                "The edge rail is a slim floating strip on the left or right screen edge. It starts hidden; move the pointer to its activator area and a subtle hint shows that the rail is about to appear, so it stays out of the way until wanted.",
            ),
            EntrySpec::Described {
                label: "Readings",
                detail: "CPU, GPU, memory, disk, battery and network follow real usage. Four show at once; the wheel or the dots at the foot scroll longer lists.",
            },
            EntrySpec::Described {
                label: "Usage styles",
                detail: "Ring, Bar or Graph per rail, chosen in Settings. Graph draws recent real samples; unavailable items never show invented lines.",
            },
            EntrySpec::Described {
                label: "Drag position",
                detail: "The grip at the top moves the rail. The activator follows, stays inside the work area above the taskbar, and the position is saved.",
            },
            EntrySpec::Described {
                label: "Popup details",
                detail: "Quick views and popups stay inside the monitor work area and never draw outside their own surface.",
            },
            EntrySpec::Described {
                label: "Music",
                detail: "The compact music card uses the real media session for service, status, title, artist, progress and controls, and says so when nothing plays.",
            },
            EntrySpec::Described {
                label: "Settings",
                detail: "Rail visibility, side, size, position, motion, style, theme, colors, items, timing, thresholds, quiet hours and update latency are saved on this PC.",
            },
            EntrySpec::Described {
                label: "Music auto-hide",
                detail: "The music disc stays hidden until a real media session is playing, and the preview reflects the saved layout, colors and theme.",
            },
            EntrySpec::Described {
                label: "Readable popups",
                detail: "Quick cards and the music and settings panels keep a minimum readable scale when the rail is shrunk, and stay inside the work area.",
            },
            EntrySpec::Note(
                "Rail pop-ups and cards follow the app theme and keep opaque surfaces where the design requires them.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Shield,
        title: "Cleanup and safety",
        entries: &[
            EntrySpec::Paragraph(
                "Cleanup works only on the Windows memory lists and caches you select. Nothing runs until you press Start cleanup and confirm.",
            ),
            EntrySpec::Described {
                label: "Operations",
                detail: "Standby list (low or all), working sets, modified and combined page lists, registry cache, modified file cache and system file cache.",
            },
            EntrySpec::Described {
                label: "Risk and cost",
                detail: "Each row on the Cleanup page shows its risk and what it costs programs that are already running.",
            },
            EntrySpec::Described {
                label: "Presets",
                detail: "Conservative, Advanced and Custom pick a safe starting set; each operation can still be toggled.",
            },
            EntrySpec::Described {
                label: "Preview",
                detail: "Estimates come from the latest memory snapshot. When one is impossible, the row says Unavailable and gives the reason.",
            },
            EntrySpec::Described {
                label: "Receipt",
                detail: "After a run, the last receipt lists every operation that succeeded or failed, with its duration, native error and memory change.",
            },
            EntrySpec::Described {
                label: "Process safety",
                detail: "Stop and Restart are for normal processes only; critical, protected, system, session-mismatched and this app's own never are. Explorer restarts only.",
            },
            EntrySpec::Described {
                label: "Identity re-check",
                detail: "The process identity is checked again before confirmation and immediately before execution; any mismatch cancels the action.",
            },
            EntrySpec::Described {
                label: "Audit",
                detail: "Every allowed or refused process action is written to a local audit log.",
            },
            EntrySpec::Note(
                "Cleanup is demand-driven: removing cached pages is not the same as repairing a slow PC, and Windows rebuilds caches as they are needed.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Calendar,
        title: "Schedules",
        entries: &[
            EntrySpec::Paragraph(
                "Schedules run cleanup without you opening the window. Each schedule is separate, can be enabled or disabled, and shows its trigger, next run and chosen operations.",
            ),
            EntrySpec::Described {
                label: "Triggers",
                detail: "Memory consumption at or above a chosen percentage, or time-based runs at sign-in or on a repeating interval.",
            },
            EntrySpec::Described {
                label: "Control",
                detail: "Choose operations and protected processes per schedule, edit its name and values, and remove it when it is no longer needed.",
            },
            EntrySpec::Described {
                label: "Calendar view",
                detail: "Scheduled slots sit beside actual run markers; browse dates and open a day's details. A day with no runs says so.",
            },
            EntrySpec::Described {
                label: "Missed and failed runs",
                detail: "They are shown as what really happened, with the reason available in Activity.",
            },
            EntrySpec::Note(
                "Sign-in and interval schedules use Windows Task Scheduler; the app mirrors each change and reports a failure instead of pretending it succeeded.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Activity,
        title: "Activity",
        entries: &[
            EntrySpec::Paragraph("Activity is the cleanup run log kept on this PC."),
            EntrySpec::Described {
                label: "Recorded runs",
                detail: "Every manual and scheduled run that reaches a result is recorded with time, source, duration, outcome and error details.",
            },
            EntrySpec::Described {
                label: "Filter and export",
                detail: "Filter by time range, export CSV or JSON to a location you choose, and clear run records explicitly.",
            },
            EntrySpec::Described {
                label: "Clearing",
                detail: "Clearing run records is separate from usage history and metric history.",
            },
            EntrySpec::Described {
                label: "Empty state",
                detail: "When no runs have been recorded, the page says so instead of showing examples.",
            },
        ],
    },
    SectionSpec {
        icon: Icon::Clock,
        title: "Usage history",
        entries: &[
            EntrySpec::Paragraph(
                "Usage history is the local record of what this PC was doing over time: a focused page over the app's usage archive, recorded metric history and cleanup runs.",
            ),
            EntrySpec::Described {
                label: "Local archive",
                detail: "Foreground app time, activations, battery sessions and metric samples are kept in a local JSON file with no silent 90-day trim.",
            },
            EntrySpec::Described {
                label: "Calendar and timeline",
                detail: "A month calendar marks recorded days; the selected day shows a timeline of foreground sessions plus app, battery and sample totals.",
            },
            EntrySpec::Described {
                label: "Search, sort and export",
                detail: "Search foreground apps and sessions, sort by time, opens, peak memory, CPU or name, and export as JSON or sectioned CSV via Save.",
            },
            EntrySpec::Described {
                label: "Foreground sections",
                detail: "Every tracked app, foreground session and battery session with charge, duration and rate. The latest day is compared with the previous one.",
            },
            EntrySpec::Described {
                label: "Honest limits",
                detail: "Only local read-only foreground, battery and process data is recorded. Window titles, URLs and command lines are not captured.",
            },
            EntrySpec::Described {
                label: "Sampling",
                detail: "Polling follows the update latency setting, so timings are sampled snapshots, not continuous tracing.",
            },
            EntrySpec::Described {
                label: "Empty reasons",
                detail: "Before enough data exists, empty charts and panels say why; no sample sessions or invented lifespan years are shown.",
            },
            EntrySpec::Described {
                label: "Clearing",
                detail: "Clearing usage data is its own action and does not clear cleanup Activity or metric history.",
            },
            EntrySpec::Note(
                "This archive records only from the time it starts keeping data; earlier periods have no samples.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Settings,
        title: "Settings and appearance",
        entries: &[
            EntrySpec::Paragraph(
                "Settings groups its controls into six sections with a compact jump bar: Appearance & display, Charts, Edge rail, Alerts & quiet hours, Schedule, and Data & maintenance. Every control is stored for this PC and this account.",
            ),
            EntrySpec::Described {
                label: "Appearance & display",
                detail: "Light, Dark, AMOLED and System themes, AMOLED as the dark style for System, icon packs, window and startup choices, and app UI and text scaling.",
            },
            EntrySpec::Described {
                label: "Charts",
                detail: "Timeline fill direction, From left or From right, each shown as a small labelled diagram, plus the shared chart height with minus, plus and Reset.",
            },
            EntrySpec::Described {
                label: "Visual family",
                detail: "Controls, cards and charts share one visual family and follow the theme.",
            },
            EntrySpec::Described {
                label: "Update latency",
                detail: "One global selector sets how often telemetry, charts, history sampling and rail readings refresh. There is no separate value hidden on another page.",
            },
            EntrySpec::Described {
                label: "Alerts & quiet hours",
                detail: "Memory, disk and battery thresholds, cooldown, hysteresis, tray notifications, quiet mode, quiet hours and acknowledge all.",
            },
            EntrySpec::Described {
                label: "Protected processes",
                detail: "Protect extra processes from cleanup and process actions; critical system processes are always refused.",
            },
            EntrySpec::Described {
                label: "Maintenance",
                detail: "Copy diagnostic details to the clipboard, import previous cleanup choices, and clear reading history.",
            },
            EntrySpec::Note("Search finds these controls directly by name."),
        ],
    },
    SectionSpec {
        icon: Icon::Search,
        title: "Search",
        entries: &[
            EntrySpec::Paragraph(
                "Search is the fast way to reach a page, setting or action without hunting through the sidebar.",
            ),
            EntrySpec::Described {
                label: "Open search",
                detail: "Open it from the magnifier in the top bar or with Ctrl+K, type part of a name or topic, and pick a result with the keyboard.",
            },
            EntrySpec::Described {
                label: "Actions",
                detail: "Actions such as Refresh telemetry, Start cleanup and Toggle quiet mode can be run straight from the results.",
            },
            EntrySpec::Described {
                label: "Coverage",
                detail: "Search covers every page, including this About page, as well as the settings and actions it can run.",
            },
        ],
    },
    SectionSpec {
        icon: Icon::Save,
        title: "Local files and privacy",
        entries: &[
            EntrySpec::Paragraph(
                "Norlith Cleaner keeps its data on this PC. Nothing is uploaded, and there is no account or cloud sync.",
            ),
            EntrySpec::Bullet(
                "Settings, metric history, the usage history archive, cleanup Activity and the process audit log are separate local files in the app's data folder.",
            ),
            EntrySpec::Bullet(
                "Each clear action is scoped to one store, so clearing one does not erase another.",
            ),
            EntrySpec::Bullet(
                "Sampling is read-only: the app reads system counters, processes and media session metadata to draw its pages; it does not read documents, passwords or browsing history.",
            ),
            EntrySpec::Bullet(
                "Copy diagnostic details puts a local summary of app state on the clipboard only when you press the button.",
            ),
            EntrySpec::Note(
                "Preview data is opt-in for chart demonstration, is clearly marked as Preview, and never replaces live readings in normal use.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Alert,
        title: "Limits and honesty",
        entries: &[
            EntrySpec::Paragraph(
                "Some things are outside Windows or outside this app. They are named here rather than hidden.",
            ),
            EntrySpec::Bullet(
                "No cloud features: there is no online account, sync, remote monitoring or automatic update check.",
            ),
            EntrySpec::Bullet(
                "Per-process battery drain is not reliably exposed by Windows, so it is not shown as a number. Battery health and capacity appear only when firmware provides design and full-charge data.",
            ),
            EntrySpec::Bullet(
                "GPU engine and memory figures depend on what the graphics driver reports; missing readings and missing devices are labelled unavailable. NPU activity is reported separately when Windows exposes a neural engine and its memory counters.",
            ),
            EntrySpec::Bullet(
                "An unavailable reading always says why. A stale reading is marked Stale; a value is never replaced by zero or a guess.",
            ),
            EntrySpec::Bullet(
                "Usage history and metric history contain only what was recorded while the app was running; nothing is reconstructed for time before it ran.",
            ),
            EntrySpec::Bullet(
                "Cleanup changes memory lists and caches only. It cannot fix faulty drivers, malware or failing hardware, and it does not promise a fixed speed-up.",
            ),
        ],
    },
];

/// How one wrapped line is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutLineStyle {
    Paragraph,
    Bullet,
    BulletContinuation,
    Note,
}

/// One measured wrapped line in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutLine {
    pub bounds: D2D_RECT_F,
    pub text: String,
    pub style: AboutLineStyle,
}

/// One hoverable entry: the measured bounds of its label plus the copy shown
/// in the tooltip when the pointer is over those bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutHover {
    pub bounds: D2D_RECT_F,
    pub title: &'static str,
    pub detail: &'static str,
}

/// Measured card geometry and wrapped lines for one About section.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutCardLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub lines: Vec<AboutLine>,
    pub hovers: Vec<AboutHover>,
}

/// Measured update-check card geometry on About.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutUpdateLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub lines: Vec<AboutLine>,
    pub buttons: Vec<D2D_RECT_F>,
}

/// Measured content-space geometry of the About page.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutLayout {
    pub header: D2D_RECT_F,
    pub lead: AboutCardLayout,
    pub update: AboutUpdateLayout,
    pub sections: Vec<AboutCardLayout>,
    pub content_height: f32,
}

fn chars_per_line(width: f32, font_size: f32) -> usize {
    if !width.is_finite() || width <= 0.0 || !font_size.is_finite() || font_size <= 0.0 {
        return 1;
    }
    charts::chars_for_width(width, font_size * CHAR_WIDTH_FACTOR).max(1)
}

fn layout_entries(
    entries: &[EntrySpec],
    left: f32,
    right: f32,
    top: f32,
) -> (Vec<AboutLine>, Vec<AboutHover>, f32) {
    let width = (right - left).max(0.0);
    let mut lines = Vec::new();
    let mut hovers = Vec::new();
    let mut y = top;
    for (entry_index, entry) in entries.iter().enumerate() {
        match *entry {
            EntrySpec::Paragraph(text) => {
                let max_chars = chars_per_line(width, TYPE_BODY);
                for text_line in charts::wrap_lines(text, max_chars, usize::MAX) {
                    lines.push(AboutLine {
                        bounds: rect(left, y, right, y + BODY_LINE_HEIGHT),
                        text: text_line,
                        style: AboutLineStyle::Paragraph,
                    });
                    y += BODY_LINE_HEIGHT;
                }
            }
            EntrySpec::Bullet(text) => {
                let indent = BULLET_INDENT.min(width * 0.4);
                let text_left = left + indent;
                let max_chars = chars_per_line((right - text_left).max(0.0), TYPE_BODY);
                let wrapped = charts::wrap_lines(text, max_chars, usize::MAX);
                for (line_index, text_line) in wrapped.into_iter().enumerate() {
                    lines.push(AboutLine {
                        bounds: rect(text_left, y, right, y + BODY_LINE_HEIGHT),
                        text: text_line,
                        style: if line_index == 0 {
                            AboutLineStyle::Bullet
                        } else {
                            AboutLineStyle::BulletContinuation
                        },
                    });
                    y += BODY_LINE_HEIGHT;
                }
            }
            EntrySpec::Described { label, detail } => {
                let indent = BULLET_INDENT.min(width * 0.4);
                let text_left = left + indent;
                let entry_top = y;
                let max_chars = chars_per_line((right - text_left).max(0.0), TYPE_BODY);
                let wrapped = charts::wrap_lines(label, max_chars, usize::MAX);
                for (line_index, text_line) in wrapped.into_iter().enumerate() {
                    lines.push(AboutLine {
                        bounds: rect(text_left, y, right, y + BODY_LINE_HEIGHT),
                        text: text_line,
                        style: if line_index == 0 {
                            AboutLineStyle::Bullet
                        } else {
                            AboutLineStyle::BulletContinuation
                        },
                    });
                    y += BODY_LINE_HEIGHT;
                }
                hovers.push(AboutHover {
                    bounds: rect(text_left, entry_top, right, y),
                    title: label,
                    detail,
                });
            }
            EntrySpec::Note(text) => {
                let max_chars = chars_per_line(width, TYPE_CAPTION);
                for text_line in charts::wrap_lines(text, max_chars, usize::MAX) {
                    lines.push(AboutLine {
                        bounds: rect(left, y, right, y + NOTE_LINE_HEIGHT),
                        text: text_line,
                        style: AboutLineStyle::Note,
                    });
                    y += NOTE_LINE_HEIGHT;
                }
            }
        }
        if entry_index + 1 < entries.len() {
            y += ENTRY_GAP;
        }
    }
    (lines, hovers, y - top)
}

fn layout_card(entries: &[EntrySpec], left: f32, top: f32, right: f32) -> AboutCardLayout {
    let left = left.max(0.0);
    let right = right.max(left);
    let pad = CARD_PADDING.min((right - left) * 0.5);
    let inner_left = left + pad;
    let inner_right = (right - pad).max(inner_left);
    let title = rect(inner_left, top + pad, inner_right, top + pad + TITLE_HEIGHT);
    let body_top = title.bottom + TITLE_BODY_GAP;
    let (lines, hovers, body_height) = layout_entries(entries, inner_left, inner_right, body_top);
    let card = rect(left, top, right, body_top + body_height + pad);
    AboutCardLayout {
        card,
        title,
        lines,
        hovers,
    }
}

fn update_status_lines(
    status: &UpdateStatus,
    blocker: Option<&str>,
) -> Vec<(String, AboutLineStyle)> {
    let current = env!("CARGO_PKG_VERSION");
    let mut lines = match status {
        UpdateStatus::Idle => vec![
            (
                "Check the official GitHub Releases page for a newer stable version. Checking only reads public release information; nothing is downloaded or installed automatically.".to_string(),
                AboutLineStyle::Paragraph,
            ),
            (
                format!(
                    "Installed: Norlith Cleaner version {current}. Manual download from the release page remains available."
                ),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::Checking => vec![(
            "Checking GitHub Releases...".to_string(),
            AboutLineStyle::Paragraph,
        )],
        UpdateStatus::Checked(check) => match check {
            norlith_core::update::UpdateCheck::UpToDate { .. } => vec![
                (check.summary(), AboutLineStyle::Paragraph),
                (
                    format!("Installed version: {current}. Nothing was downloaded."),
                    AboutLineStyle::Note,
                ),
            ],
            norlith_core::update::UpdateCheck::NewerAvailable {
                title,
                notes,
                asset,
                ..
            } => {
                let size = crate::history_store::format_storage_size(asset.size_bytes);
                let mut lines = vec![
                    (check.summary(), AboutLineStyle::Paragraph),
                    (
                        format!("{title} - {notes}"),
                        AboutLineStyle::Note,
                    ),
                    (
                        format!("Release file: {} ({size}).", asset.name),
                        AboutLineStyle::Note,
                    ),
                ];
                if notes.is_empty() {
                    lines.remove(1);
                }
                match blocker {
                    Some(reason) => {
                        lines.push((
                            "In-app download and install are off until the boot recorder registration is cleared. View releases opens the official GitHub Releases page for a manual download."
                                .to_string(),
                            AboutLineStyle::Note,
                        ));
                        lines.push((reason.to_string(), AboutLineStyle::Note));
                    }
                    None => lines.push((
                        "Download update verifies the signed manifest, signature and archive before staging files under the protected update folder. Install and restart keeps the previous version in a protected backup and restores it if the trial fails."
                            .to_string(),
                        AboutLineStyle::Note,
                    )),
                }
                lines
            }
            norlith_core::update::UpdateCheck::NoNewerRelease { .. } => vec![
                (check.summary(), AboutLineStyle::Paragraph),
                ("No update is offered.".to_string(), AboutLineStyle::Note),
            ],
        },
        UpdateStatus::Blocked(version) => vec![
            (
                format!(
                    "Norlith Cleaner {version} was rolled back on this PC after failing its trial, so it will not be offered for in-app install again."
                ),
                AboutLineStyle::Paragraph,
            ),
            (
                "Open the release page manually to download a later release.".to_string(),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::Downloading(version) => vec![
            (
                format!("Downloading and verifying Norlith Cleaner {version}..."),
                AboutLineStyle::Paragraph,
            ),
            (
                "The signed manifest, signature and archive are checked before files are staged under the protected update folder."
                    .to_string(),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::ReadyToInstall(version) => match blocker {
            Some(reason) => vec![
                (
                    format!(
                        "Norlith Cleaner {version} is downloaded and verified, but in-app installation is off right now."
                    ),
                    AboutLineStyle::Paragraph,
                ),
                (reason.to_string(), AboutLineStyle::Note),
                (
                    "Open Settings > Data & maintenance to remove the boot recorder registration. View releases remains available for a manual download."
                        .to_string(),
                    AboutLineStyle::Note,
                ),
            ],
            None => vec![
                (
                    format!(
                        "Norlith Cleaner {version} is downloaded and verified and ready to install."
                    ),
                    AboutLineStyle::Paragraph,
                ),
                (
                    "Install and restart backs up your profile, swaps the program with a protected helper, runs a trial, and restores the previous version if the trial fails."
                        .to_string(),
                    AboutLineStyle::Note,
                ),
            ],
        },
        UpdateStatus::DownloadFailed(error) => vec![
            (
                format!("The update couldn't be downloaded safely: {error}"),
                AboutLineStyle::Paragraph,
            ),
            (
                "Nothing was installed. Check your connection or open the release page manually."
                    .to_string(),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::Installing(version) => vec![
            (
                format!(
                    "Installing Norlith Cleaner {version}. The app will close and reopen when the trial is ready."
                ),
                AboutLineStyle::Paragraph,
            ),
            (
                "If the trial fails, the previous version is restored and this version is not offered again."
                    .to_string(),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::InstallFailed(error) => vec![
            (
                format!("The update couldn't be started: {error}"),
                AboutLineStyle::Paragraph,
            ),
            (
                "Nothing was replaced; the manual release page is still available.".to_string(),
                AboutLineStyle::Note,
            ),
        ],
        UpdateStatus::Failed(error) => vec![
            (
                format!("Couldn't check for updates: {error}"),
                AboutLineStyle::Paragraph,
            ),
            (
                "Check your connection, or open the release page manually.".to_string(),
                AboutLineStyle::Note,
            ),
        ],
    };
    let already_explained = matches!(
        status,
        UpdateStatus::Checked(norlith_core::update::UpdateCheck::NewerAvailable { .. })
            | UpdateStatus::ReadyToInstall(_)
            | UpdateStatus::Installing(_)
    );
    if let Some(reason) = blocker {
        if !already_explained {
            lines.push((reason.to_string(), AboutLineStyle::Note));
        }
    }
    lines
}

fn layout_update_card(
    status: &UpdateStatus,
    blocker: Option<&str>,
    left: f32,
    top: f32,
    right: f32,
) -> AboutUpdateLayout {
    let left = left.max(0.0);
    let right = right.max(left);
    let pad = CARD_PADDING.min((right - left) * 0.5);
    let inner_left = left + pad;
    let inner_right = (right - pad).max(inner_left);
    let title = rect(inner_left, top + pad, inner_right, top + pad + TITLE_HEIGHT);
    let mut y = title.bottom + TITLE_BODY_GAP;
    let mut lines = Vec::new();
    for (text, style) in update_status_lines(status, blocker) {
        let (font_size, line_height) = match style {
            AboutLineStyle::Paragraph
            | AboutLineStyle::Bullet
            | AboutLineStyle::BulletContinuation => (TYPE_BODY, BODY_LINE_HEIGHT),
            AboutLineStyle::Note => (TYPE_CAPTION, NOTE_LINE_HEIGHT),
        };
        let max_chars = chars_per_line(inner_right - inner_left, font_size);
        for text_line in charts::wrap_lines(&text, max_chars, usize::MAX) {
            lines.push(AboutLine {
                bounds: rect(inner_left, y, inner_right, y + line_height),
                text: text_line,
                style,
            });
            y += line_height;
        }
        y += 4.0;
    }
    if !lines.is_empty() {
        y += ENTRY_GAP;
    }
    let gap = SPACE_2;
    let count = if update_middle_action(status, blocker).is_some() {
        3
    } else {
        2
    };
    let inner_width = inner_right - inner_left;
    let horizontal = if count == 3 {
        inner_width >= 520.0
    } else {
        inner_width >= 360.0
    };
    let mut buttons = Vec::with_capacity(count);
    if horizontal {
        let button_width = ((inner_width - gap * (count as f32 - 1.0)) / count as f32).max(0.0);
        for index in 0..count {
            let left_edge = inner_left + index as f32 * (button_width + gap);
            buttons.push(rect(
                left_edge,
                y,
                (left_edge + button_width).min(inner_right),
                y + UPDATE_BUTTON_HEIGHT,
            ));
        }
        y += UPDATE_BUTTON_HEIGHT;
    } else {
        for index in 0..count {
            let top_edge = y + index as f32 * (UPDATE_BUTTON_HEIGHT + gap);
            buttons.push(rect(
                inner_left,
                top_edge,
                inner_right,
                top_edge + UPDATE_BUTTON_HEIGHT,
            ));
        }
        y += UPDATE_BUTTON_HEIGHT * count as f32 + gap * (count as f32 - 1.0);
    }
    AboutUpdateLayout {
        card: rect(left, top, right, y + pad),
        title,
        lines,
        buttons,
    }
}

/// Lays out the About page for a content width and update-check state.
pub fn layout_for_status(width: f32, status: &UpdateStatus) -> AboutLayout {
    layout_for_status_with_blocker(width, status, None)
}

/// Lays out the About page including why in-app update offers are blocked.
pub fn layout_for_status_with_blocker(
    width: f32,
    status: &UpdateStatus,
    blocker: Option<&str>,
) -> AboutLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let lead = layout_card(LEAD_ENTRIES, 0.0, y, width);
    y = lead.card.bottom + CARD_GAP;
    let update = layout_update_card(status, blocker, 0.0, y, width);
    y = update.card.bottom + CARD_GAP;

    let columns = if width >= TWO_COLUMN_MIN_WIDTH { 2 } else { 1 };
    let card_width = if columns == 2 {
        ((width - CARD_GAP) / 2.0).max(0.0)
    } else {
        width
    };
    let mut sections = Vec::with_capacity(SECTIONS.len());
    let mut index = 0;
    while index < SECTIONS.len() {
        let row_end = (index + columns).min(SECTIONS.len());
        let mut row_bottom = y;
        for column in 0..columns {
            let Some(spec) = SECTIONS.get(index + column) else {
                break;
            };
            let left = if column == 0 {
                0.0
            } else {
                card_width + CARD_GAP
            };
            let right = if column + 1 == columns {
                width
            } else {
                left + card_width
            };
            let card = layout_card(spec.entries, left, y, right);
            row_bottom = row_bottom.max(card.card.bottom);
            sections.push(card);
        }
        y = row_bottom + CARD_GAP;
        index = row_end;
    }
    let sections_bottom = sections
        .iter()
        .map(|card| card.card.bottom)
        .fold(update.card.bottom.max(lead.card.bottom), f32::max);
    AboutLayout {
        header,
        lead,
        update,
        sections,
        content_height: sections_bottom + BOTTOM_PADDING,
    }
}

/// Lays out the About page for a content width and the idle update state.
pub fn layout_for(width: f32) -> AboutLayout {
    layout_for_status(width, &UpdateStatus::Idle)
}

/// Measures the About page from the active page context.
pub fn layout(context: &PageContext<'_>) -> AboutLayout {
    let blocker = context.shell.update_install_blocker();
    layout_for_status_with_blocker(
        context.content_width,
        &context.shell.update_status(),
        blocker.as_deref(),
    )
}

/// Returns the measured content height of the About page.
pub fn content_height(context: &PageContext<'_>) -> f32 {
    layout(context).content_height
}

/// Interactive regions returned by the About page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let status = context.shell.update_status();
    let mut hits = Vec::new();
    let checking = matches!(status, UpdateStatus::Checking);
    command_hit(
        &mut hits,
        context,
        measured.update.buttons[0],
        Action::Command(PageCommand::CheckForUpdates),
        Some(CHECK_UPDATES_FOCUS),
        !checking,
    );
    let blocker = context.shell.update_install_blocker();
    let action = update_middle_action(&status, blocker.as_deref());
    if let Some(action) = action {
        let (command, focus, enabled) = match action {
            UpdateAction::Download { enabled } => {
                (PageCommand::DownloadUpdate, DOWNLOAD_UPDATE_FOCUS, enabled)
            }
            UpdateAction::Install { enabled } => (
                PageCommand::InstallUpdateAndRestart,
                INSTALL_UPDATE_FOCUS,
                enabled,
            ),
            UpdateAction::Maintenance => (
                PageCommand::JumpSettingsSection(super::settings::SettingsSection::Data),
                RECORDER_MAINTENANCE_FOCUS,
                true,
            ),
        };
        command_hit(
            &mut hits,
            context,
            measured.update.buttons[1],
            Action::Command(command),
            Some(focus),
            enabled,
        );
    }
    let open_index = if action.is_some() { 2 } else { 1 };
    command_hit(
        &mut hits,
        context,
        measured.update.buttons[open_index],
        Action::Command(PageCommand::OpenLatestReleasePage),
        Some(OPEN_RELEASE_FOCUS),
        true,
    );
    hits
}

fn draw_text_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &AboutCardLayout,
    icon: Icon,
    title: &str,
) {
    let card_bounds = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card_bounds) <= 0.0 || height(card_bounds) <= 0.0 {
        return;
    }
    canvas.card(card_bounds);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(canvas, icon, title_bounds, title);
    for line in &layout.lines {
        let line_bounds = screen_rect(context.viewport, line.bounds, context.scroll_offset);
        if width(line_bounds) <= 0.0 || height(line_bounds) <= 0.0 {
            continue;
        }
        match line.style {
            AboutLineStyle::Paragraph => {
                canvas.text_body(&line.text, line_bounds, brush_ref(&canvas.brushes.ink));
            }
            AboutLineStyle::Bullet | AboutLineStyle::BulletContinuation => {
                if line.style == AboutLineStyle::Bullet {
                    let dot_x = (line_bounds.left - BULLET_INDENT + 5.0)
                        .max(card_bounds.left + SPACE_2)
                        .min(line_bounds.left);
                    canvas.fill_circle(
                        dot_x,
                        line_bounds.top + BODY_LINE_HEIGHT * 0.5,
                        2.5,
                        brush_ref(&canvas.brushes.accent),
                    );
                }
                canvas.text_body(&line.text, line_bounds, brush_ref(&canvas.brushes.ink));
            }
            AboutLineStyle::Note => {
                canvas.text_caption(&line.text, line_bounds, brush_ref(&canvas.brushes.muted));
            }
        }
    }
}

fn draw_update_card(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &AboutUpdateLayout) {
    let card_bounds = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card_bounds) <= 0.0 || height(card_bounds) <= 0.0 {
        return;
    }
    canvas.card(card_bounds);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(canvas, Icon::Download, title_bounds, "Updates");
    for line in &layout.lines {
        let line_bounds = screen_rect(context.viewport, line.bounds, context.scroll_offset);
        if width(line_bounds) <= 0.0 || height(line_bounds) <= 0.0 {
            continue;
        }
        match line.style {
            AboutLineStyle::Note => {
                canvas.text_caption(&line.text, line_bounds, brush_ref(&canvas.brushes.muted));
            }
            _ => {
                canvas.text_body(&line.text, line_bounds, brush_ref(&canvas.brushes.ink));
            }
        }
    }
    let status = context.shell.update_status();
    let checking = matches!(status, UpdateStatus::Checking);
    let blocker = context.shell.update_install_blocker();
    let action = update_middle_action(&status, blocker.as_deref());
    draw_command_button_icon(
        canvas,
        context,
        layout.buttons[0],
        Icon::Download,
        "Check for updates",
        if action.is_some() {
            ButtonKind::Secondary
        } else {
            ButtonKind::Primary
        },
        Action::Command(PageCommand::CheckForUpdates),
        Some(CHECK_UPDATES_FOCUS),
        !checking,
    );
    if let Some(action) = action {
        let (label, icon, command, focus, enabled) = match action {
            UpdateAction::Download { enabled } => (
                "Download update",
                Icon::Download,
                PageCommand::DownloadUpdate,
                DOWNLOAD_UPDATE_FOCUS,
                enabled,
            ),
            UpdateAction::Install { enabled } => (
                "Install and restart",
                Icon::Download,
                PageCommand::InstallUpdateAndRestart,
                INSTALL_UPDATE_FOCUS,
                enabled,
            ),
            UpdateAction::Maintenance => (
                "Recorder maintenance",
                Icon::Settings,
                PageCommand::JumpSettingsSection(super::settings::SettingsSection::Data),
                RECORDER_MAINTENANCE_FOCUS,
                true,
            ),
        };
        draw_command_button_icon(
            canvas,
            context,
            layout.buttons[1],
            icon,
            label,
            ButtonKind::Primary,
            Action::Command(command),
            Some(focus),
            enabled,
        );
    }
    let open_index = if action.is_some() { 2 } else { 1 };
    draw_command_button_icon(
        canvas,
        context,
        layout.buttons[open_index],
        Icon::Info,
        "View releases",
        ButtonKind::Secondary,
        Action::Command(PageCommand::OpenLatestReleasePage),
        Some(OPEN_RELEASE_FOCUS),
        true,
    );
}

/// The hover entry under a screen-space pointer, with the visible part of its
/// bounds so an entry scrolled off the page is never reported.
fn hovered_entry<'a>(
    hovers: &'a [AboutHover],
    mouse: Option<(f32, f32)>,
    viewport: D2D_RECT_F,
    scroll_offset: f32,
) -> Option<(&'a AboutHover, D2D_RECT_F)> {
    let (x, y) = mouse?;
    hovers.iter().find_map(|hover| {
        let visible = clip_rect(screen_rect(viewport, hover.bounds, scroll_offset), viewport)?;
        (x >= visible.left && x <= visible.right && y >= visible.top && y <= visible.bottom)
            .then_some((hover, visible))
    })
}

/// Tooltip area and anchor for one hovered entry: the box opens beside the
/// entry label and stays inside the visible page.
fn tooltip_placement(entry: D2D_RECT_F, viewport: D2D_RECT_F) -> (D2D_RECT_F, Point) {
    let anchor = Point::new(entry.left as f64, (entry.top + height(entry) * 0.5) as f64);
    (viewport, anchor)
}

/// Paints the tooltip for the hover entry under the pointer, above the cards.
fn draw_hover_tooltip(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &AboutLayout) {
    let cards = std::iter::once(&layout.lead).chain(layout.sections.iter());
    for card in cards {
        let Some((hover, bounds)) = hovered_entry(
            &card.hovers,
            context.mouse,
            context.viewport,
            context.scroll_offset,
        ) else {
            continue;
        };
        let (area, anchor) = tooltip_placement(bounds, context.viewport);
        charts::draw_tooltip(canvas, area, anchor, hover.title, hover.detail);
        return;
    }
}

/// Paints the About page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    with_card_entrance(canvas, context, 0, measured.lead.card, |canvas, context| {
        draw_text_card(canvas, context, &measured.lead, Icon::Info, LEAD_TITLE);
    });
    with_card_entrance(
        canvas,
        context,
        1,
        measured.update.card,
        |canvas, context| {
            draw_update_card(canvas, context, &measured.update);
        },
    );
    for (index, (card, spec)) in measured.sections.iter().zip(SECTIONS.iter()).enumerate() {
        with_card_entrance(canvas, context, index + 2, card.card, |canvas, context| {
            draw_text_card(canvas, context, card, spec.icon, spec.title);
        });
    }
    draw_hover_tooltip(canvas, context, &measured);
    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    fn rects_overlap(a: D2D_RECT_F, b: D2D_RECT_F) -> bool {
        a.left < b.right - 1e-3
            && b.left < a.right - 1e-3
            && a.top < b.bottom - 1e-3
            && b.top < a.bottom - 1e-3
    }

    fn assert_card_fits(card: &AboutCardLayout, page_width: f32) {
        assert!(card.card.left >= -1e-3);
        assert!(card.card.right <= page_width + 1e-3);
        assert!(card.card.top < card.card.bottom);
        assert!(card.title.left >= card.card.left - 1e-3);
        assert!(card.title.right <= card.card.right + 1e-3);
        assert!(card.title.top >= card.card.top - 1e-3);
        assert!(card.title.bottom <= card.card.bottom + 1e-3);
        assert!(!card.lines.is_empty());
        for line in &card.lines {
            assert!(!line.text.is_empty());
            assert!(
                !line.text.contains('…'),
                "About copy must wrap without truncation: {}",
                line.text
            );
            assert!(line.bounds.left >= card.card.left - 1e-3);
            assert!(line.bounds.right <= card.card.right - CARD_PADDING + 1e-3);
            assert!(line.bounds.top >= card.title.bottom - 1e-3);
            assert!(line.bounds.top < line.bounds.bottom);
            assert!(line.bounds.bottom <= card.card.bottom - CARD_PADDING + 1e-3);
        }
    }

    fn assert_cards_do_not_overlap(cards: &[&AboutCardLayout]) {
        for (index, card) in cards.iter().enumerate() {
            for other in cards.iter().skip(index + 1) {
                assert!(
                    !rects_overlap(card.card, other.card),
                    "cards overlap: ({}, {}) vs ({}, {})",
                    card.card.left,
                    card.card.top,
                    other.card.left,
                    other.card.top
                );
            }
        }
    }

    #[test]
    fn update_action_swaps_to_recorder_maintenance_when_blocked() {
        let newer = norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap();
        let reason = "The boot recorder is active.";
        assert_eq!(
            update_action(&UpdateStatus::ReadyToInstall(newer), Some(reason)),
            Some(UpdateAction::Maintenance)
        );
        assert_eq!(
            update_action(&UpdateStatus::ReadyToInstall(newer), None),
            Some(UpdateAction::Install { enabled: true })
        );
        assert_eq!(
            update_action(&UpdateStatus::Idle, Some(reason)),
            None,
            "idle status has no install action"
        );
        assert_eq!(
            update_middle_action(&UpdateStatus::Idle, Some(reason)),
            Some(UpdateAction::Maintenance),
            "blocked About still offers explicit recorder maintenance"
        );
        assert_eq!(update_middle_action(&UpdateStatus::Idle, None), None);
        assert_eq!(
            update_middle_action(&UpdateStatus::Downloading(newer), Some(reason)),
            Some(UpdateAction::Download { enabled: false }),
            "an in-flight download keeps its disabled action slot"
        );
    }

    #[test]
    fn blocked_update_card_offers_recorder_maintenance_and_view_releases() {
        let newer = norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap();
        let reason = "The boot recorder is active. In-app updates stay off while it is registered; stop and remove its registration in Settings > Data & maintenance, or use View releases for a manual update.";
        for (width, status) in [
            (720.0_f32, UpdateStatus::Idle),
            (400.0, UpdateStatus::ReadyToInstall(newer)),
            (300.0, UpdateStatus::ReadyToInstall(newer)),
        ] {
            let layout = layout_for_status_with_blocker(width, &status, Some(reason));
            assert_eq!(
                layout.update.buttons.len(),
                3,
                "blocked card offers Check, Recorder maintenance and View releases"
            );
            assert!(layout
                .update
                .lines
                .iter()
                .any(|line| line.text.contains("boot recorder")));
            assert!(layout.update.card.bottom <= layout.sections[0].card.top + 1e-3);
            for button in &layout.update.buttons {
                assert!(button.left >= layout.update.card.left - 1e-3);
                assert!(button.right <= layout.update.card.right + 1e-3);
                assert!(button.bottom <= layout.update.card.bottom + 1e-3);
            }
            for first in 0..layout.update.buttons.len() {
                for second in first + 1..layout.update.buttons.len() {
                    assert!(!rects_overlap(
                        layout.update.buttons[first],
                        layout.update.buttons[second]
                    ));
                }
            }
        }
    }

    #[test]
    fn update_card_fits_every_width_and_status_without_overlap() {
        let current = norlith_core::update::ReleaseVersion::parse("0.1.0").unwrap();
        let statuses = [
            UpdateStatus::Idle,
            UpdateStatus::Checking,
            UpdateStatus::Checked(norlith_core::update::UpdateCheck::UpToDate { current }),
            UpdateStatus::Checked(norlith_core::update::UpdateCheck::NewerAvailable {
                current,
                version: norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap(),
                title: "Norlith Cleaner v0.2.0".to_string(),
                notes: "A longer release note describing chart fixes and update behavior in detail."
                    .to_string(),
                asset: norlith_core::update::ReleaseAsset {
                    name: "NorlithCleaner-0.2.0-win-x64.zip".to_string(),
                    size_bytes: 12_345_678,
                    download_url: "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip".to_string(),
                },
                manifest: norlith_core::update::ReleaseAsset {
                    name: "NorlithCleaner-0.2.0-win-x64.manifest.json".to_string(),
                    size_bytes: 2048,
                    download_url: "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.manifest.json".to_string(),
                },
                signature: norlith_core::update::ReleaseAsset {
                    name: "NorlithCleaner-0.2.0-win-x64.zip.sig".to_string(),
                    size_bytes: 64,
                    download_url: "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip.sig".to_string(),
                },
            }),
            UpdateStatus::Blocked(norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap()),
            UpdateStatus::Downloading(norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap()),
            UpdateStatus::ReadyToInstall(
                norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap(),
            ),
            UpdateStatus::DownloadFailed("The download was truncated.".to_string()),
            UpdateStatus::Installing(norlith_core::update::ReleaseVersion::parse("0.2.0").unwrap()),
            UpdateStatus::InstallFailed("The update helper could not be started.".to_string()),
            UpdateStatus::Failed("The update server returned HTTP 500.".to_string()),
        ];
        for width in [720.0_f32, 400.0, 300.0] {
            for status in &statuses {
                let layout = layout_for_status(width, status);
                assert!(layout.lead.card.bottom <= layout.update.card.top + 1e-3);
                assert!(layout.update.card.bottom <= layout.sections[0].card.top + 1e-3);
                assert!(layout.update.card.left >= -1e-3);
                assert!(layout.update.card.right <= width + 1e-3);
                assert!(!layout.update.lines.is_empty());
                for line in &layout.update.lines {
                    assert!(line.bounds.left >= layout.update.card.left - 1e-3);
                    assert!(line.bounds.right <= layout.update.card.right + 1e-3);
                    assert!(line.bounds.top >= layout.update.title.bottom - 1e-3);
                    assert!(line.bounds.bottom <= layout.update.card.bottom + 1e-3);
                }
                for button in &layout.update.buttons {
                    assert!(button.left >= layout.update.card.left - 1e-3);
                    assert!(button.right <= layout.update.card.right + 1e-3);
                    assert!(button.bottom <= layout.update.card.bottom + 1e-3);
                    assert!(button.top >= layout.update.title.bottom - 1e-3);
                }
                for first in 0..layout.update.buttons.len() {
                    for second in first + 1..layout.update.buttons.len() {
                        assert!(!rects_overlap(
                            layout.update.buttons[first],
                            layout.update.buttons[second]
                        ));
                    }
                }
                assert!(layout.content_height >= layout.update.card.bottom);
            }
        }
    }

    #[test]
    fn layout_at_400_uses_one_column_without_overlap_or_cutoff() {
        let width = 400.0;
        let layout = layout_for(width);
        assert_eq!(layout.sections.len(), SECTIONS.len());
        assert!(layout.lead.card.top >= layout.header.bottom);
        assert!(layout
            .lead
            .lines
            .iter()
            .any(|line| line.text.contains(env!("CARGO_PKG_VERSION"))));
        let cards: Vec<&AboutCardLayout> = std::iter::once(&layout.lead)
            .chain(layout.sections.iter())
            .collect();
        for card in &cards {
            assert_card_fits(card, width);
            assert!(card.card.bottom <= layout.content_height + 1e-3);
        }
        assert_cards_do_not_overlap(&cards);
        for pair in layout.sections.windows(2) {
            assert!(pair[0].card.bottom <= pair[1].card.top + 1e-3);
            close(pair[0].card.left, pair[1].card.left);
            close(pair[0].card.right, pair[1].card.right);
        }
        let last_bottom = layout.sections.last().expect("section cards").card.bottom;
        assert!(layout.content_height > last_bottom);
        close(layout.content_height, last_bottom + BOTTOM_PADDING);
    }

    #[test]
    fn layout_at_720_uses_two_columns_without_overlap_or_cutoff() {
        let width = 720.0;
        let layout = layout_for(width);
        assert_eq!(layout.sections.len(), SECTIONS.len());
        assert!(layout.lead.card.top >= layout.header.bottom);
        let cards: Vec<&AboutCardLayout> = std::iter::once(&layout.lead)
            .chain(layout.sections.iter())
            .collect();
        for card in &cards {
            assert_card_fits(card, width);
            assert!(card.card.bottom <= layout.content_height + 1e-3);
        }
        assert_cards_do_not_overlap(&cards);
        // First row sits side by side in two equal columns.
        let first = &layout.sections[0];
        let second = &layout.sections[1];
        close(first.card.top, second.card.top);
        assert!(first.card.right <= second.card.left + 1e-3);
        assert!(second.card.right <= width + 1e-3);
        close(first.card.left, 0.0);
        close(second.card.right, width);
        close(width_of(first.card), width_of(second.card));
        let last_bottom = cards
            .iter()
            .map(|card| card.card.bottom)
            .fold(0.0_f32, f32::max);
        assert!(layout.content_height > last_bottom);
        close(layout.content_height, last_bottom + BOTTOM_PADDING);
    }

    fn width_of(bounds: D2D_RECT_F) -> f32 {
        bounds.right - bounds.left
    }

    fn described_details() -> Vec<(&'static str, &'static str)> {
        SECTIONS
            .iter()
            .flat_map(|section| section.entries.iter())
            .filter_map(|entry| match *entry {
                EntrySpec::Described { label, detail } => Some((label, detail)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hover_entries_sit_inside_their_cards_without_overlapping() {
        for page_width in [720.0_f32, 400.0, 300.0] {
            let layout = layout_for(page_width);
            let mut hovered_cards = 0;
            for card in std::iter::once(&layout.lead).chain(layout.sections.iter()) {
                if !card.hovers.is_empty() {
                    hovered_cards += 1;
                }
                for hover in &card.hovers {
                    assert!(!hover.title.is_empty());
                    assert!(!hover.detail.is_empty());
                    assert!(hover.bounds.left >= card.card.left - 1e-3);
                    assert!(hover.bounds.right <= card.card.right + 1e-3);
                    assert!(hover.bounds.top >= card.title.bottom - 1e-3);
                    assert!(hover.bounds.bottom <= card.card.bottom - CARD_PADDING + 1e-3);
                    assert!(hover.bounds.top < hover.bounds.bottom);
                }
                for pair in card.hovers.windows(2) {
                    assert!(pair[0].bounds.bottom <= pair[1].bounds.top + 1e-3);
                }
            }
            assert!(hovered_cards > 1, "described sections expose hover copy");
        }
    }

    #[test]
    fn hover_details_fit_the_tooltip_copy_width() {
        // The shared tooltip wraps detail to four caption lines at up to 360
        // DIP wide, about 150 characters, so every detail stays inside that.
        for (label, detail) in described_details() {
            assert!(
                detail.chars().count() <= 150,
                "hover detail for {label} is too long for the tooltip: {} chars",
                detail.chars().count()
            );
        }
    }

    #[test]
    fn hovered_entry_matches_the_label_under_the_pointer() {
        let width = 720.0;
        let layout = layout_for(width);
        let viewport = rect(216.0, 64.0, 216.0 + width + SPACE_4, 900.0);
        let card = layout
            .sections
            .iter()
            .find(|card| !card.hovers.is_empty())
            .expect("a described section");
        let hover = &card.hovers[0];
        let bounds = screen_rect(viewport, hover.bounds, 0.0);
        let hit = hovered_entry(
            &card.hovers,
            Some((bounds.left + 2.0, bounds.top + 2.0)),
            viewport,
            0.0,
        )
        .expect("hover hit");
        assert_eq!(hit.0.title, hover.title);
        assert_eq!(hit.0.detail, hover.detail);
        assert!(hovered_entry(&card.hovers, None, viewport, 0.0).is_none());
        assert!(hovered_entry(
            &card.hovers,
            Some((bounds.left - SPACE_4, bounds.top + 2.0)),
            viewport,
            0.0
        )
        .is_none());
        // Scrolled far above the viewport the entry is no longer visible.
        assert!(hovered_entry(
            &card.hovers,
            Some((bounds.left + 2.0, bounds.top + 2.0)),
            viewport,
            10_000.0
        )
        .is_none());
    }

    #[test]
    fn hover_tooltips_stay_inside_the_visible_page() {
        let viewport = rect(216.0, 64.0, 976.0, 700.0);
        let details = described_details();
        let (label, detail) = details[0];
        for entry in [
            rect(240.0, 80.0, 900.0, 101.0),
            rect(240.0, 660.0, 900.0, 681.0),
        ] {
            let (area, anchor) = tooltip_placement(entry, viewport);
            let placed = charts::place_tooltip(area, anchor, charts::tooltip_size(label, detail));
            assert!(placed.left >= viewport.left - 1e-3);
            assert!(placed.right <= viewport.right + 1e-3);
            assert!(placed.top >= viewport.top - 1e-3);
            assert!(placed.bottom <= viewport.bottom + 1e-3);
            assert!(width_of(placed) > 0.0 && height(placed) > 0.0);
        }
    }
}
