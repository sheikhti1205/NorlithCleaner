//! Drawing for the main window and the page pictures, in device-independent pixels.

use norlith_core::memory::MemoryDisplay;
use norlith_core::operations::{
    CleanupPreset, CleanupPresetCatalog, MemoryOperation, MemoryOperationCatalog, OperationRisk,
};
use norlith_core::settings::{AppTheme, CleanerSettings, RailEdge, RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP};

use windows::core::{w, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING,
};

use crate::state::{Page, Shell};
use crate::theme::{self, Palette};

/// What a pointer gesture on the window asks the shell to do.
#[derive(Debug, Clone, Copy)]
pub enum Action {
    Navigate(Page),
    Clean,
    Refresh,
    ToggleOperation(MemoryOperation),
    ApplyPreset(CleanupPreset),
    SetTheme(AppTheme),
    ToggleAutoStart,
    ImportLegacy,
    ToggleCloseToTray,
    ToggleRail,
    SetRailEdge(RailEdge),
    SetRailSize(u32),
    CopyDiagnostics,
}

const SIDEBAR_LEFT: f32 = 16.0;
const SIDEBAR_WIDTH: f32 = 216.0;
const CONTENT_LEFT: f32 = 264.0;

fn button(target: &ID2D1RenderTarget, r: D2D_RECT_F, fill: &ID2D1Brush, radius: f32) {
    let shape = D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    };
    let _ = unsafe { target.FillRoundedRectangle(&shape, fill) };
}

fn line(target: &ID2D1RenderTarget, x: f32, y: f32, width: f32, height: f32, fill: &ID2D1Brush) {
    let shape = rounded(x, y, width.max(0.0), height, height / 2.0);
    let _ = unsafe { target.FillRoundedRectangle(&shape, fill) };
}

fn draw_page(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &Palette,
    shell: &Shell,
    settings: &CleanerSettings,
    width: f32,
    height: f32,
) -> Result<()> {
    let ink = unsafe { target.CreateSolidColorBrush(&palette.ink, None)? };
    let secondary = unsafe { target.CreateSolidColorBrush(&palette.secondary, None)? };
    let panel = unsafe { target.CreateSolidColorBrush(&palette.panel, None)? };
    let panel_alt = unsafe { target.CreateSolidColorBrush(&palette.panel_alt, None)? };
    let accent = unsafe { target.CreateSolidColorBrush(&palette.accent, None)? };
    let on_accent = unsafe { target.CreateSolidColorBrush(&palette.on_accent, None)? };
    let hover = unsafe { target.CreateSolidColorBrush(&palette.hover, None)? };
    let border = unsafe { target.CreateSolidColorBrush(&palette.border, None)? };
    let track = unsafe { target.CreateSolidColorBrush(&palette.track, None)? };

    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    let page = shell.current_page();

    // Sidebar.
    let sidebar = rounded(SIDEBAR_LEFT, 16.0, SIDEBAR_WIDTH, (height - 32.0).max(120.0), 14.0);
    let _ = unsafe { target.FillRoundedRectangle(&sidebar, &panel) };
    text(
        target,
        write,
        "Norlith Cleaner",
        22.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(36.0, 34.0, 212.0, 38.0),
        &ink,
    )?;
    text(
        target,
        write,
        "Memory, with care.",
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(36.0, 70.0, 212.0, 22.0),
        &secondary,
    )?;

    for (index, item) in [Page::Overview, Page::Cleanup, Page::Settings].iter().enumerate() {
        let y = 124.0 + index as f32 * 52.0;
        let selected = *item == page;
        if selected {
            button(target, rect(28.0, y, 220.0, y + 44.0), &hover, 10.0);
            line(target, 28.0, y + 8.0, 4.0, 28.0, &accent);
        }
        let brush = if selected { &ink } else { &secondary };
        text(
            target,
            write,
            item.title(),
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(48.0, y + 12.0, 200.0, 24.0),
            brush,
        )?;
    }

    // Page heading.
    text(
        target,
        write,
        page.title(),
        28.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT, 34.0, right, 42.0),
        &ink,
    )?;
    text(
        target,
        write,
        page.subtitle(),
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 72.0, right, 30.0),
        &secondary,
    )?;

    match page {
        Page::Overview => draw_overview(
            target, write, shell, palette, right, &ink, &secondary, &panel, &accent,
            &on_accent, &track, &border,
        )?,
        Page::Cleanup => draw_cleanup(
            target, write, shell, settings, right, &ink, &secondary, &panel_alt, &accent,
            &hover, &border, &on_accent,
        )?,
        Page::Settings => draw_settings(
            target, write, shell, settings, right, &ink, &secondary, &panel_alt, &accent,
            &hover, &border, &on_accent, &track, &panel,
        )?,
    }

    let status = shell.status_text();
    if !status.is_empty() {
        text(
            target,
            write,
            &status,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT, height - 42.0, right, 24.0),
            &secondary,
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_overview(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    shell: &Shell,
    palette: &Palette,
    right: f32,
    ink: &ID2D1Brush,
    secondary: &ID2D1Brush,
    panel: &ID2D1Brush,
    accent: &ID2D1Brush,
    on_accent: &ID2D1Brush,
    track: &ID2D1Brush,
    border: &ID2D1Brush,
) -> Result<()> {
    let card = rect(CONTENT_LEFT, 110.0, right, 334.0);
    button(target, card, panel, 14.0);
    let _ = unsafe {
        target.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: card,
                radiusX: 14.0,
                radiusY: 14.0,
            },
            border,
            1.0,
            None,
        )
    };

    text(
        target,
        write,
        "PHYSICAL MEMORY",
        11.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT + 24.0, 128.0, right - 24.0, 20.0),
        secondary,
    )?;

    let reading = shell.memory_snapshot();
    if let Some(snapshot) = reading.snapshot {
        let used = snapshot.used_physical_bytes();
        let share = MemoryDisplay::percent_of(used, snapshot.total_physical_bytes) / 100.0;
        let share = share.clamp(0.0, 1.0);
        let figure = format!("{:.0}%", share * 100.0);
        text(
            target,
            write,
            &figure,
            44.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 24.0, 148.0, CONTENT_LEFT + 230.0, 62.0),
            ink,
        )?;
        let used_line = format!(
            "{} in use of {}",
            MemoryDisplay::format_bytes(used),
            MemoryDisplay::format_bytes(snapshot.total_physical_bytes)
        );
        text(
            target,
            write,
            &used_line,
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 236.0, 154.0, right - 24.0, 24.0),
            ink,
        )?;
        let available = format!(
            "Available {}",
            MemoryDisplay::format_bytes(snapshot.available_physical_bytes)
        );
        text(
            target,
            write,
            &available,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT + 236.0, 180.0, right - 24.0, 22.0),
            secondary,
        )?;
        let commit_used = snapshot.commit_charge_bytes.min(snapshot.commit_limit_bytes);
        let commit = format!(
            "Commit {} of {}",
            MemoryDisplay::format_bytes(commit_used),
            MemoryDisplay::format_bytes(snapshot.commit_limit_bytes)
        );
        text(
            target,
            write,
            &commit,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT + 236.0, 202.0, right - 24.0, 22.0),
            secondary,
        )?;

        let bar_x = CONTENT_LEFT + 24.0;
        let bar_width = (right - CONTENT_LEFT - 48.0).max(40.0);
        line(target, bar_x, 238.0, bar_width, 10.0, track);
        let fill = unsafe { target.CreateSolidColorBrush(&theme::ramp(share), None)? };
        line(target, bar_x, 238.0, bar_width * share, 10.0, &fill);
        let _ = palette;
    } else {
        text(
            target,
            write,
            "Reading the machine",
            28.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 24.0, 152.0, right - 24.0, 40.0),
            ink,
        )?;
        let message = reading
            .error
            .clone()
            .unwrap_or_else(|| "The memory reading has not arrived yet.".to_string());
        text(
            target,
            write,
            &message,
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT + 24.0, 198.0, right - 24.0, 24.0),
            secondary,
        )?;
    }

    let running = shell.is_running();
    let clean_rect = rect(CONTENT_LEFT + 24.0, 274.0, CONTENT_LEFT + 174.0, 310.0);
    button(target, clean_rect, accent, 8.0);
    text(
        target,
        write,
        if running { "Cleaning…" } else { "Clean now" },
        14.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(clean_rect.left, clean_rect.top + 8.0, clean_rect.right, 26.0),
        on_accent,
    )?;
    let refresh_rect = rect(CONTENT_LEFT + 186.0, 274.0, CONTENT_LEFT + 304.0, 310.0);
    button(target, refresh_rect, track, 8.0);
    text(
        target,
        write,
        "Refresh",
        14.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(refresh_rect.left, refresh_rect.top + 8.0, refresh_rect.right, 26.0),
        ink,
    )?;
    text(
        target,
        write,
        "Clean now (Ctrl+Enter)   Read again (Ctrl+R)",
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT + 320.0, 288.0, right - 10.0, 20.0),
        secondary,
    )?;

    let selection = CleanupPresetCatalog::name_for(&shell.current_settings().operations);
    text(
        target,
        write,
        &format!("Selection: {}.", crate::state::preset_name(selection)),
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 352.0, right, 24.0),
        secondary,
    )?;
    if let Some(report) = shell.last_run() {
        let change = report.available_bytes_change();
        let signed = if change >= 0 {
            format!("+{}", MemoryDisplay::format_bytes(change as u64))
        } else {
            format!("-{}", MemoryDisplay::format_bytes(change.unsigned_abs()))
        };
        text(
            target,
            write,
            &format!("Last cleanup changed available memory by {signed}."),
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT, 378.0, right, 24.0),
            secondary,
        )?;
    }
    if let Some(warning) = shell.load_warning() {
        text(
            target,
            write,
            &warning,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT, 408.0, right, 44.0),
            secondary,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_cleanup(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    shell: &Shell,
    settings: &CleanerSettings,
    right: f32,
    ink: &ID2D1Brush,
    secondary: &ID2D1Brush,
    panel_alt: &ID2D1Brush,
    accent: &ID2D1Brush,
    hover: &ID2D1Brush,
    border: &ID2D1Brush,
    on_accent: &ID2D1Brush,
) -> Result<()> {
    let current = norlith_core::settings::current_preset(settings);
    let presets = [
        (CleanupPreset::Conservative, "Conservative"),
        (CleanupPreset::Custom, "Custom"),
        (CleanupPreset::Advanced, "Advanced"),
    ];
    for (index, (preset, label)) in presets.iter().enumerate() {
        let x = CONTENT_LEFT + index as f32 * 116.0;
        let r = rect(x, 108.0, x + 108.0, 140.0);
        let selected = *preset == current;
        button(target, r, if selected { accent } else { panel_alt }, 9.0);
        text(
            target,
            write,
            label,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(r.left, r.top + 8.0, r.right, 24.0),
            if selected { on_accent } else { ink },
        )?;
    }
    let restore_rect = rect(right - 154.0, 108.0, right, 140.0);
    button(target, restore_rect, hover, 9.0);
    text(
        target,
        write,
        "Restore recommended",
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(restore_rect.left, restore_rect.top + 9.0, restore_rect.right, 24.0),
        ink,
    )?;

    let operations = MemoryOperationCatalog::all();
    for (index, info) in operations.iter().enumerate() {
        let y = 152.0 + index as f32 * 50.0;
        let row = rect(CONTENT_LEFT, y, right, y + 44.0);
        button(target, row, panel_alt, 9.0);
        let _ = unsafe {
            target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: row,
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                border,
                1.0,
                None,
            )
        };
        let checked = settings.operations.contains(&info.operation);
        let box_rect = rounded(CONTENT_LEFT + 14.0, y + 13.0, 18.0, 18.0, 4.0);
        let _ = unsafe {
            if checked {
                target.FillRoundedRectangle(&box_rect, accent)
            } else {
                target.DrawRoundedRectangle(&box_rect, border, 1.5, None)
            }
        };
        if checked {
            text(
                target,
                write,
                "x",
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                rect(CONTENT_LEFT + 18.0, y + 13.0, CONTENT_LEFT + 36.0, 20.0),
                on_accent,
            )?;
        }
        text(
            target,
            write,
            info.display_name,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 44.0, y + 5.0, right - 140.0, 20.0),
            ink,
        )?;
        let risk = match info.risk {
            OperationRisk::Low => "Low impact on running programs",
            OperationRisk::Moderate => "Moderate impact on running programs",
            OperationRisk::High => "High impact on running programs",
        };
        text(
            target,
            write,
            risk,
            10.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(right - 180.0, y + 7.0, right - 12.0, 18.0),
            secondary,
        )?;
        let detail = shorten(&format!("{} {}", info.description, info.trade_off), 92);
        text(
            target,
            write,
            &detail,
            10.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT + 44.0, y + 23.0, right - 12.0, 18.0),
            secondary,
        )?;
    }

    if shell.is_running() {
        text(
            target,
            write,
            "Running the selected operations…",
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT, 560.0, right, 22.0),
            secondary,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_settings(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    shell: &Shell,
    settings: &CleanerSettings,
    right: f32,
    ink: &ID2D1Brush,
    secondary: &ID2D1Brush,
    panel_alt: &ID2D1Brush,
    accent: &ID2D1Brush,
    hover: &ID2D1Brush,
    border: &ID2D1Brush,
    on_accent: &ID2D1Brush,
    track: &ID2D1Brush,
    panel: &ID2D1Brush,
) -> Result<()> {
    let section = |label: &str, y: f32| -> Result<()> {
        text(
            target,
            write,
            label,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT, y, right, 20.0),
            ink,
        )
    };

    section("Appearance", 104.0)?;
    let themes = [
        (AppTheme::System, "Follow Windows", 142.0),
        (AppTheme::Light, "Light", 84.0),
        (AppTheme::Dark, "Dark", 76.0),
    ];
    let mut x = CONTENT_LEFT;
    for (value, label, width) in themes {
        let r = rect(x, 128.0, x + width, 158.0);
        let selected = settings.theme == value;
        button(target, r, if selected { accent } else { panel_alt }, 8.0);
        text(
            target,
            write,
            label,
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(r.left, r.top + 8.0, r.right, 22.0),
            if selected { on_accent } else { ink },
        )?;
        x += width + 8.0;
    }

    section("Starting with Windows", 174.0)?;
    let sign_in = shell.sign_in_registered();
    let sign_rect = rect(CONTENT_LEFT, 198.0, CONTENT_LEFT + 116.0, 230.0);
    button(target, sign_rect, if sign_in { accent } else { panel_alt }, 8.0);
    text(
        target,
        write,
        if sign_in { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(sign_rect.left, sign_rect.top + 8.0, sign_rect.right, 24.0),
        if sign_in { on_accent } else { ink },
    )?;
    text(
        target,
        write,
        "Start when I sign in",
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT + 128.0, 198.0, right, 20.0),
        ink,
    )?;
    text(
        target,
        write,
        "On an administrator account it starts with the permissions it already asks for.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT + 128.0, 216.0, right, 18.0),
        secondary,
    )?;
    let sign_note = shell
        .sign_in_message()
        .unwrap_or_else(|| format!("The sign-in entry is {}.", crate::state::registered_word(sign_in)));
    text(
        target,
        write,
        &shorten(&sign_note, 96),
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 238.0, right, 20.0),
        secondary,
    )?;

    section("From Windows Memory Cleaner", 266.0)?;
    let import_rect = rect(CONTENT_LEFT, 290.0, CONTENT_LEFT + 208.0, 322.0);
    button(target, import_rect, hover, 8.0);
    text(
        target,
        write,
        "Review what would be imported",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(import_rect.left, import_rect.top + 8.0, import_rect.right, 24.0),
        ink,
    )?;
    let import_note = match &shell.import_preview {
        Some(preview) => format!(
            "{} operation(s) found; start with Windows: {}.",
            preview.operations.len(),
            crate::state::registered_word(preview.run_at_logon)
        ),
        None => "No Windows Memory Cleaner settings were found on this PC.".to_string(),
    };
    text(
        target,
        write,
        &import_note,
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 330.0, right, 20.0),
        secondary,
    )?;

    section("Notification area", 356.0)?;
    let close_rect = rect(CONTENT_LEFT, 380.0, CONTENT_LEFT + 116.0, 412.0);
    button(target, close_rect, if settings.close_to_tray { accent } else { panel_alt }, 8.0);
    text(
        target,
        write,
        if settings.close_to_tray { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(close_rect.left, close_rect.top + 8.0, close_rect.right, 24.0),
        if settings.close_to_tray { on_accent } else { ink },
    )?;
    text(
        target,
        write,
        "Keep running when the window is closed",
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT + 128.0, 388.0, right, 22.0),
        ink,
    )?;

    section("Edge rail", 424.0)?;
    let rail_rect = rect(CONTENT_LEFT, 448.0, CONTENT_LEFT + 116.0, 480.0);
    button(target, rail_rect, if settings.rail_enabled { accent } else { panel_alt }, 8.0);
    text(
        target,
        write,
        if settings.rail_enabled { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(rail_rect.left, rail_rect.top + 8.0, rail_rect.right, 24.0),
        if settings.rail_enabled { on_accent } else { ink },
    )?;
    let left_rect = rect(CONTENT_LEFT + 128.0, 448.0, CONTENT_LEFT + 200.0, 480.0);
    let right_rect = rect(CONTENT_LEFT + 208.0, 448.0, CONTENT_LEFT + 280.0, 480.0);
    button(
        target,
        left_rect,
        if settings.rail_edge == RailEdge::Left { accent } else { panel_alt },
        8.0,
    );
    button(
        target,
        right_rect,
        if settings.rail_edge == RailEdge::Right { accent } else { panel_alt },
        8.0,
    );
    text(
        target,
        write,
        "Left",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(left_rect.left, left_rect.top + 8.0, left_rect.right, 22.0),
        if settings.rail_edge == RailEdge::Left { on_accent } else { ink },
    )?;
    text(
        target,
        write,
        "Right",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(right_rect.left, right_rect.top + 8.0, right_rect.right, 22.0),
        if settings.rail_edge == RailEdge::Right { on_accent } else { ink },
    )?;

    let slider = slider_rect(right).unwrap_or(rect(CONTENT_LEFT + 300.0, 452.0, right - 8.0, 476.0));
    text(
        target,
        write,
        "Rail size",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(slider.left, 432.0, right, 18.0),
        ink,
    )?;
    let dip = shell.slider_value();
    let fraction = (dip.saturating_sub(RAIL_SIZE_MIN_DIP)) as f32
        / (RAIL_SIZE_MAX_DIP - RAIL_SIZE_MIN_DIP) as f32;
    line(target, slider.left, slider.top + 11.0, slider.right - slider.left, 6.0, track);
    line(
        target,
        slider.left,
        slider.top + 11.0,
        (slider.right - slider.left) * fraction,
        6.0,
        accent,
    );
    let knob_x = slider.left + (slider.right - slider.left) * fraction;
    let knob = D2D1_ROUNDED_RECT {
        rect: rect(knob_x - 8.0, slider.top + 4.0, knob_x + 8.0, slider.top + 24.0),
        radiusX: 8.0,
        radiusY: 8.0,
    };
    let _ = unsafe { target.FillRoundedRectangle(&knob, panel) };
    let _ = unsafe { target.DrawRoundedRectangle(&knob, accent, 2.0, None) };
    let size_text = format!(
        "{dip} DIP ({:.2}×) — range {RAIL_SIZE_MIN_DIP}–{RAIL_SIZE_MAX_DIP}",
        dip as f32 / norlith_core::settings::RAIL_WIDTH_DIP as f32
    );
    text(
        target,
        write,
        &size_text,
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(slider.left, 482.0, right, 20.0),
        secondary,
    )?;

    let diagnostics_rect = rect(CONTENT_LEFT, 526.0, CONTENT_LEFT + 164.0, 558.0);
    button(target, diagnostics_rect, hover, 8.0);
    text(
        target,
        write,
        "Copy diagnostics",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(diagnostics_rect.left, diagnostics_rect.top + 8.0, diagnostics_rect.right, 24.0),
        ink,
    )?;

    let version = format!("Norlith Cleaner {}", env!("CARGO_PKG_VERSION"));
    text(
        target,
        write,
        &version,
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT, 574.0, right, 20.0),
        ink,
    )?;
    text(
        target,
        write,
        "Successor to Windows Memory Cleaner. GPL-3.0.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 594.0, right, 18.0),
        secondary,
    )?;
    let settings_path = shell.settings_path.to_string_lossy();
    text(
        target,
        write,
        &shorten(&format!("Settings: {settings_path}"), 104),
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 612.0, right, 18.0),
        secondary,
    )?;
    let _ = border;
    Ok(())
}

fn slider_rect(right: f32) -> Option<D2D_RECT_F> {
    let left = CONTENT_LEFT + 306.0;
    if right - left < 90.0 {
        return None;
    }
    Some(rect(left, 448.0, right - 8.0, 480.0))
}

/// Maps a pointer x in the rail-size slider to a DIP value.
pub fn slider_value_at(width: f32, x: f32) -> u32 {
    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    let Some(slider) = slider_rect(right) else {
        return norlith_core::settings::RAIL_SIZE_DEFAULT_DIP;
    };
    let fraction = ((x - slider.left) / (slider.right - slider.left)).clamp(0.0, 1.0);
    (RAIL_SIZE_MIN_DIP as f32 + (RAIL_SIZE_MAX_DIP - RAIL_SIZE_MIN_DIP) as f32 * fraction).round() as u32
}

/// Returns whether a point is on the rail-size slider.
pub fn on_slider(width: f32, x: f32, y: f32) -> bool {
    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    let Some(slider) = slider_rect(right) else {
        return false;
    };
    x >= slider.left - 10.0 && x <= slider.right + 10.0 && y >= slider.top - 6.0 && y <= slider.bottom + 6.0
}

/// What control is under a pointer, with the current width of the window.
pub fn hit(shell: &Shell, width: f32, x: f32, y: f32) -> Option<Action> {
    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    for (index, page) in [Page::Overview, Page::Cleanup, Page::Settings].iter().enumerate() {
        let top = 124.0 + index as f32 * 52.0;
        if x >= 28.0 && x <= 220.0 && y >= top && y <= top + 44.0 {
            return Some(Action::Navigate(*page));
        }
    }

    match shell.current_page() {
        Page::Overview => {
            if x >= CONTENT_LEFT + 24.0
                && x <= CONTENT_LEFT + 174.0
                && y >= 274.0
                && y <= 310.0
            {
                return Some(Action::Clean);
            }
            if x >= CONTENT_LEFT + 186.0
                && x <= CONTENT_LEFT + 304.0
                && y >= 274.0
                && y <= 310.0
            {
                return Some(Action::Refresh);
            }
        }
        Page::Cleanup => {
            for (index, (preset, _)) in [
                CleanupPreset::Conservative,
                CleanupPreset::Custom,
                CleanupPreset::Advanced,
            ]
            .iter()
            .enumerate()
            {
                let left = CONTENT_LEFT + index as f32 * 116.0;
                if x >= left && x <= left + 108.0 && y >= 108.0 && y <= 140.0 {
                    return Some(Action::ApplyPreset(*preset));
                }
            }
            if x >= right - 154.0 && x <= right && y >= 108.0 && y <= 140.0 {
                return Some(Action::ApplyPreset(CleanupPreset::Conservative));
            }
            let operations = MemoryOperationCatalog::all();
            for (index, info) in operations.iter().enumerate() {
                let top = 152.0 + index as f32 * 50.0;
                if x >= CONTENT_LEFT && x <= right && y >= top && y <= top + 44.0 {
                    return Some(Action::ToggleOperation(info.operation));
                }
            }
        }
        Page::Settings => {
            let theme_hits = [
                (AppTheme::System, 0.0, 142.0),
                (AppTheme::Light, 150.0, 234.0),
                (AppTheme::Dark, 242.0, 318.0),
            ];
            if y >= 128.0 && y <= 158.0 {
                for (theme, left, end) in theme_hits {
                    if x >= CONTENT_LEFT + left && x <= CONTENT_LEFT + end {
                        return Some(Action::SetTheme(theme));
                    }
                }
            }
            if x >= CONTENT_LEFT && x <= CONTENT_LEFT + 116.0 && y >= 198.0 && y <= 230.0 {
                return Some(Action::ToggleAutoStart);
            }
            if x >= CONTENT_LEFT
                && x <= CONTENT_LEFT + 208.0
                && y >= 290.0
                && y <= 322.0
            {
                return Some(Action::ImportLegacy);
            }
            if x >= CONTENT_LEFT && x <= CONTENT_LEFT + 116.0 && y >= 380.0 && y <= 412.0 {
                return Some(Action::ToggleCloseToTray);
            }
            if x >= CONTENT_LEFT && x <= CONTENT_LEFT + 116.0 && y >= 448.0 && y <= 480.0 {
                return Some(Action::ToggleRail);
            }
            if x >= CONTENT_LEFT + 128.0 && x <= CONTENT_LEFT + 200.0 && y >= 448.0 && y <= 480.0 {
                return Some(Action::SetRailEdge(RailEdge::Left));
            }
            if x >= CONTENT_LEFT + 208.0 && x <= CONTENT_LEFT + 280.0 && y >= 448.0 && y <= 480.0 {
                return Some(Action::SetRailEdge(RailEdge::Right));
            }
            if on_slider(width, x, y) {
                return Some(Action::SetRailSize(slider_value_at(width, x)));
            }
            if x >= CONTENT_LEFT
                && x <= CONTENT_LEFT + 164.0
                && y >= 526.0
                && y <= 558.0
            {
                return Some(Action::CopyDiagnostics);
            }
        }
    }
    None
}

/// Draws the whole window onto whatever render target is supplied.
pub fn draw(
    target: &ID2D1RenderTarget,
    shell: &Shell,
    width: f32,
    height: f32,
) {
    let settings = shell.current_settings();
    let light = theme::is_light(&settings);
    let palette = theme::palette(light);
    let _ = draw_page_checked(target, shell, &settings, &palette, width, height);
}

fn draw_page_checked(
    target: &ID2D1RenderTarget,
    shell: &Shell,
    settings: &CleanerSettings,
    palette: &Palette,
    width: f32,
    height: f32,
) -> Result<()> {
    let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
    unsafe {
        target.Clear(Some(&palette.bg as *const D2D1_COLOR_F));
    }
    draw_page(target, &write, palette, shell, settings, width, height)
}

fn text(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    value: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
) -> Result<()> {
    let format = text_format(write, size, weight)?;
    let units: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        target.DrawText(
            &units,
            &format,
            &bounds,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

fn text_format(
    write: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let format = write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        Ok(format)
    }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn rounded(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        radiusX: radius,
        radiusY: radius,
    }
}

fn shorten(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    let mut out: String = value.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}
