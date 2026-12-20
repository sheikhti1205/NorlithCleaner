//! About page: a readable guide to every feature, storage rule and limit.
//!
//! The page is text-only and has no controls. All copy is wrapped to the
//! available card width during layout so the same measured geometry drives
//! both painting and the layout tests; nothing is truncated or clipped at the
//! minimum window width.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::ui::charts;
use crate::ui::icons::Icon;
use crate::ui::tokens::{SPACE_2, SPACE_4, TYPE_BODY, TYPE_CAPTION};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas};

use super::{
    draw_card_title, draw_page_heading, page_header_layout, screen_rect, with_card_entrance,
    HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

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
            EntrySpec::Bullet(
                "Overview: the live summary for the whole PC, with headline readings, charts and the top processes. Summary cards open their own pages.",
            ),
            EntrySpec::Bullet("CPU: total processor activity and per-core readings."),
            EntrySpec::Bullet(
                "Memory: physical and committed memory, how memory is used, and top memory processes.",
            ),
            EntrySpec::Bullet(
                "GPU and devices: graphics adapters, engines, video memory and processes where Windows reports them.",
            ),
            EntrySpec::Bullet(
                "NPU: a separate page for neural processing unit activity and dedicated/shared memory when Windows exposes a neural engine; the NPU never counts as GPU activity.",
            ),
            EntrySpec::Bullet(
                "Storage: physical disks and their volumes, capacity, live read and write activity, and drive health when Windows exposes it.",
            ),
            EntrySpec::Bullet(
                "Battery: power state, charge, charging rate, estimated time remaining, and design versus full-charge capacity when firmware reports it.",
            ),
            EntrySpec::Bullet(
                "Network: adapters, link speed, live receive and send rates, and totals since the app started.",
            ),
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
            EntrySpec::Bullet(
                "Readings: CPU, GPU, memory, disk, battery and network items follow real machine usage with readable unavailable states. Four items show at once; use the wheel or the dots at the foot of the rail to scroll through longer lists.",
            ),
            EntrySpec::Bullet(
                "Usage styles: choose Ring, Bar or Graph per rail from Settings. Graph draws the recent real samples; unavailable items never show invented lines.",
            ),
            EntrySpec::Bullet(
                "Drag position: use the grip at the top of the rail to move it up or down. The activator moves with it, the position stays inside the monitor work area above the taskbar, and the position is saved.",
            ),
            EntrySpec::Bullet(
                "Popup details: quick views and popups stay inside the monitor work area and never draw outside their own surface.",
            ),
            EntrySpec::Bullet(
                "Music: the compact music card uses the real media session on this PC for service, status, title, artist, progress and play controls. When nothing is playing it says so instead of showing sample track data.",
            ),
            EntrySpec::Bullet(
                "Settings: rail visibility, side, size, position, motion, usage style, theme presets, gradient rings, per-ring and disc colors, item visibility and order, music auto-hide, rail/toast timing, alert thresholds and clearance margins, quiet hours and update latency are stored for this PC. Auto-hide keeps the music disc hidden until a real media session is playing; the preview reflects the saved layout, colors and theme.",
            ),
            EntrySpec::Bullet(
                "Readable popups: quick cards and the music and settings panels keep a minimum readable scale when the rail itself is shrunk, and stay inside the work area.",
            ),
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
            EntrySpec::Bullet(
                "Operations: standby list (low priority or all), working sets, modified page list, combined page list, registry cache, modified file cache and system file cache. Each row shows its risk and what it costs programs that are already running.",
            ),
            EntrySpec::Bullet(
                "Presets: Conservative, Advanced and Custom pick a safe starting set; you can still toggle each operation.",
            ),
            EntrySpec::Bullet(
                "Preview: estimates come from the latest memory snapshot. When an estimate is impossible, the row says Unavailable and gives the reason.",
            ),
            EntrySpec::Bullet(
                "Receipt: after a run, the last receipt lists every operation that succeeded or failed, with its duration, native error and the measured change in available memory.",
            ),
            EntrySpec::Bullet(
                "Process safety: Stop and Restart are offered only for normal processes. Critical, protected, system, session-mismatched and this app's own processes are never offered; Explorer is restart-only. The identity of the process is checked again before confirmation and immediately before execution, and any mismatch cancels the action.",
            ),
            EntrySpec::Bullet(
                "Audit: every allowed or refused process action is written to a local audit log.",
            ),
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
            EntrySpec::Bullet(
                "Triggers: memory consumption at or above a chosen percentage, or time-based runs at sign-in or on a repeating interval.",
            ),
            EntrySpec::Bullet(
                "Control: choose operations and protected processes per schedule, edit the name and values, and remove a schedule when it is no longer needed.",
            ),
            EntrySpec::Bullet(
                "Calendar view: see scheduled slots beside actual run markers, navigate dates, and open a day's details. A day with no runs says so honestly; the calendar never invents runs.",
            ),
            EntrySpec::Bullet(
                "Missed and failed runs: they are shown as what really happened, with the reason available in Activity.",
            ),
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
            EntrySpec::Bullet(
                "Every manual and scheduled run that reaches a result is recorded with time, source, duration, success or failure, and error details.",
            ),
            EntrySpec::Bullet(
                "Filter by time range, export CSV or JSON to a location you choose, and clear run records explicitly. Clearing is separate from usage history and metric history.",
            ),
            EntrySpec::Bullet(
                "When no runs have been recorded, the page says so instead of showing examples.",
            ),
        ],
    },
    SectionSpec {
        icon: Icon::Clock,
        title: "Usage history",
        entries: &[
            EntrySpec::Paragraph(
                "Usage history is the local record of what this PC was doing over time: a focused page over the app's usage archive, recorded metric history and cleanup runs.",
            ),
            EntrySpec::Bullet(
                "Local archive: foreground app time, observed activations, battery sessions and recorded metric samples are kept in a local JSON file without a silent 90-day trim; only an explicit Clear removes them.",
            ),
            EntrySpec::Bullet(
                "Calendar and timeline: a month calendar marks recorded days and allows date browsing with Prev, Next, Today and day selection. The selected day shows a timeline of foreground sessions plus totals for apps, battery sessions and metric samples.",
            ),
            EntrySpec::Bullet(
                "Search, sort and export: search foreground apps and sessions, sort them by time, opens, peak memory, CPU or name, and export the complete local archive as JSON or sectioned CSV through the Windows Save dialog.",
            ),
            EntrySpec::Bullet(
                "Foreground sections: every tracked app, every foreground session and battery sessions with charge, duration and rate readings when Windows exposes them. The latest recorded day is compared with the previous day using only recorded coverage.",
            ),
            EntrySpec::Bullet(
                "Honest limits: only local read-only foreground, battery and process data is recorded. Window titles, URLs and command lines are not captured. Polling follows the update latency setting, so timings are sampled snapshots, not continuous tracing.",
            ),
            EntrySpec::Bullet(
                "Empty reasons: before enough data exists, empty charts and panels say why; no sample sessions or invented lifespan years are shown.",
            ),
            EntrySpec::Bullet(
                "Clearing usage data is its own action and does not clear cleanup Activity or metric history.",
            ),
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
                "Settings contains only controls that change the app, stored for this PC and this account.",
            ),
            EntrySpec::Bullet(
                "Appearance: Light, Dark, AMOLED and System themes. AMOLED is an explicit true-black choice, including as the dark style for System. Controls, cards and charts share one visual family and follow the theme.",
            ),
            EntrySpec::Bullet(
                "Update latency: one global selector sets how often telemetry, charts, history sampling and rail readings refresh. There is no separate value hidden on another page.",
            ),
            EntrySpec::Bullet(
                "Window and startup: start with Windows, close to the tray, and keep the rail running while the main window is closed.",
            ),
            EntrySpec::Bullet(
                "Health alerts: memory, disk and battery thresholds, cooldown, tray notifications, quiet mode, quiet hours and acknowledge all.",
            ),
            EntrySpec::Bullet(
                "Protected processes: protect extra processes from cleanup and process actions; critical system processes are always refused.",
            ),
            EntrySpec::Bullet(
                "Maintenance: copy diagnostics to the clipboard, import legacy settings, and clear metric history.",
            ),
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
            EntrySpec::Bullet(
                "Open it from the magnifier in the top bar or press Ctrl+K. Type part of a name or topic; results group pages and actions and can be selected with the keyboard.",
            ),
            EntrySpec::Bullet(
                "Actions such as Refresh telemetry, Start cleanup and Toggle quiet mode can be run straight from the results.",
            ),
            EntrySpec::Bullet(
                "Search covers every page, including this About page, as well as the settings and actions it can run.",
            ),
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
                "Copy diagnostics puts a local summary of app state on the clipboard only when you press the button.",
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

/// Measured card geometry and wrapped lines for one About section.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutCardLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub lines: Vec<AboutLine>,
}

/// Measured content-space geometry of the About page.
#[derive(Clone, Debug, PartialEq)]
pub struct AboutLayout {
    pub header: D2D_RECT_F,
    pub lead: AboutCardLayout,
    pub sections: Vec<AboutCardLayout>,
    pub content_height: f32,
}

fn chars_per_line(width: f32, font_size: f32) -> usize {
    if !width.is_finite() || width <= 0.0 || !font_size.is_finite() || font_size <= 0.0 {
        return 1;
    }
    ((width / (font_size * CHAR_WIDTH_FACTOR)).floor() as usize).max(1)
}

fn layout_entries(entries: &[EntrySpec], left: f32, right: f32, top: f32) -> (Vec<AboutLine>, f32) {
    let width = (right - left).max(0.0);
    let mut lines = Vec::new();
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
    (lines, y - top)
}

fn layout_card(entries: &[EntrySpec], left: f32, top: f32, right: f32) -> AboutCardLayout {
    let left = left.max(0.0);
    let right = right.max(left);
    let pad = CARD_PADDING.min((right - left) * 0.5);
    let inner_left = left + pad;
    let inner_right = (right - pad).max(inner_left);
    let title = rect(inner_left, top + pad, inner_right, top + pad + TITLE_HEIGHT);
    let body_top = title.bottom + TITLE_BODY_GAP;
    let (lines, body_height) = layout_entries(entries, inner_left, inner_right, body_top);
    let card = rect(left, top, right, body_top + body_height + pad);
    AboutCardLayout { card, title, lines }
}

/// Lays out the About page for a content width and card arrangement.
pub fn layout_for(width: f32) -> AboutLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let lead = layout_card(LEAD_ENTRIES, 0.0, y, width);
    y = lead.card.bottom + CARD_GAP;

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
        .fold(lead.card.bottom, f32::max);
    AboutLayout {
        header,
        lead,
        sections,
        content_height: sections_bottom + BOTTOM_PADDING,
    }
}

/// Measures the About page from the active page context.
pub fn layout(context: &PageContext<'_>) -> AboutLayout {
    layout_for(context.content_width)
}

/// Returns the measured content height of the About page.
pub fn content_height(context: &PageContext<'_>) -> f32 {
    layout(context).content_height
}

/// Interactive regions returned by the About page (the page has no controls).
pub fn hit_regions(_context: &PageContext<'_>) -> Vec<HitRegion> {
    Vec::new()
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

/// Paints the About page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    with_card_entrance(canvas, context, 0, measured.lead.card, |canvas, context| {
        draw_text_card(canvas, context, &measured.lead, Icon::Info, LEAD_TITLE);
    });
    for (index, (card, spec)) in measured.sections.iter().zip(SECTIONS.iter()).enumerate() {
        with_card_entrance(canvas, context, index + 1, card.card, |canvas, context| {
            draw_text_card(canvas, context, card, spec.icon, spec.title);
        });
    }
    PageOutput {
        content_height: measured.content_height,
        hits: Vec::new(),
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
}
