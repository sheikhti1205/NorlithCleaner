//! Drawing for the main window and the page pictures, in device-independent pixels.

use norlith_core::memory::MemoryDisplay;
use norlith_core::operations::{
    CleanupPreset, CleanupPresetCatalog, MemoryOperation, MemoryOperationCatalog, OperationRisk,
};
use norlith_core::settings::{
    AppTheme, CleanerSettings, RailEdge, RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP,
};

use windows::core::{w, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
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

/// The logical canvas the pages are laid out on, in DIPs.
pub const WIDTH: f32 = 760.0;
pub const HEIGHT: f32 = 620.0;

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
    let sidebar = rounded(
        SIDEBAR_LEFT,
        16.0,
        SIDEBAR_WIDTH,
        (height - 32.0).max(120.0),
        14.0,
    );
    let _ = unsafe { target.FillRoundedRectangle(&sidebar, &panel) };
    text(
        target,
        write,
        "Norlith Cleaner",
        22.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(36.0, 32.0, 212.0, 64.0),
        &ink,
    )?;
    text(
        target,
        write,
        "Memory, with care.",
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(36.0, 68.0, 212.0, 90.0),
        &secondary,
    )?;

    for (index, item) in Page::ALL.iter().enumerate() {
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
            rect(48.0, y + 11.0, 200.0, y + 35.0),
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
        rect(CONTENT_LEFT, 24.0, right, 64.0),
        &ink,
    )?;
    text(
        target,
        write,
        page.subtitle(),
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 68.0, right, 106.0),
        &secondary,
    )?;

    match page {
        Page::Overview => draw_overview(
            target, write, shell, palette, right, &ink, &secondary, &panel, &accent, &on_accent,
            &track, &border,
        )?,
        Page::Cleanup => draw_cleanup(
            target, write, shell, settings, right, &ink, &secondary, &panel_alt, &accent, &hover,
            &border, &on_accent,
        )?,
        Page::Settings => draw_settings(
            target, write, shell, settings, right, &ink, &secondary, &panel_alt, &accent, &hover,
            &border, &on_accent, &track, &panel,
        )?,
        Page::Cpu
        | Page::Memory
        | Page::Gpu
        | Page::DiscreteGpu
        | Page::Npu
        | Page::Storage
        | Page::Battery
        | Page::Network
        | Page::Activity
        | Page::Schedule
        | Page::Usage
        | Page::About => draw_placeholder(
            target, write, page, right, &ink, &secondary, &panel, &border,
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
            rect(CONTENT_LEFT, height - 42.0, right, height - 16.0),
            &secondary,
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_placeholder(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    page: Page,
    right: f32,
    ink: &ID2D1Brush,
    secondary: &ID2D1Brush,
    panel: &ID2D1Brush,
    border: &ID2D1Brush,
) -> Result<()> {
    let card = rect(CONTENT_LEFT, 118.0, right, 250.0);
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
        "Not built yet",
        20.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(CONTENT_LEFT + 24.0, 142.0, right - 24.0, 172.0),
        ink,
    )?;
    let detail = format!(
        "{} is not built yet. Its route and shared shell are in place.",
        page.title()
    );
    text(
        target,
        write,
        &detail,
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT + 24.0, 180.0, right - 24.0, 220.0),
        secondary,
    )?;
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
    let card = rect(CONTENT_LEFT, 118.0, right, 342.0);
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
        rect(CONTENT_LEFT + 24.0, 134.0, right - 24.0, 154.0),
        secondary,
    )?;

    let reading = shell.memory_snapshot();
    if let Some(snapshot) = reading.snapshot {
        let used = snapshot.used_physical_bytes();
        let share = (MemoryDisplay::percent_of(used, snapshot.total_physical_bytes) / 100.0)
            .clamp(0.0, 1.0) as f32;
        let figure = format!("{:.0}%", share * 100.0);
        text(
            target,
            write,
            &figure,
            44.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 24.0, 152.0, CONTENT_LEFT + 230.0, 214.0),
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
            rect(CONTENT_LEFT + 236.0, 160.0, right - 24.0, 184.0),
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
            rect(CONTENT_LEFT + 236.0, 188.0, right - 24.0, 210.0),
            secondary,
        )?;
        let commit_used = snapshot
            .commit_charge_bytes
            .min(snapshot.commit_limit_bytes);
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
            rect(CONTENT_LEFT + 236.0, 210.0, right - 24.0, 232.0),
            secondary,
        )?;

        let bar_x = CONTENT_LEFT + 24.0;
        let bar_width = (right - CONTENT_LEFT - 48.0).max(40.0);
        line(target, bar_x, 246.0, bar_width, 10.0, track);
        let fill = unsafe { target.CreateSolidColorBrush(&theme::ramp(share), None)? };
        line(target, bar_x, 246.0, bar_width * share, 10.0, &fill);
        let _ = palette;
    } else {
        text(
            target,
            write,
            "Reading the machine",
            28.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 24.0, 160.0, right - 24.0, 200.0),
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
            rect(CONTENT_LEFT + 24.0, 206.0, right - 24.0, 230.0),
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
        rect(
            clean_rect.left + 14.0,
            clean_rect.top + 8.0,
            clean_rect.right - 4.0,
            clean_rect.top + 30.0,
        ),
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
        rect(
            refresh_rect.left + 14.0,
            refresh_rect.top + 8.0,
            refresh_rect.right - 4.0,
            refresh_rect.top + 30.0,
        ),
        ink,
    )?;
    text(
        target,
        write,
        "Clean now (Ctrl+Enter)   Read again (Ctrl+R)",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT + 24.0, 316.0, right - 24.0, 338.0),
        secondary,
    )?;

    let selection = CleanupPresetCatalog::name_for(&shell.current_settings().operations);
    text(
        target,
        write,
        &format!("Selection: {}.", crate::state::preset_name(selection)),
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(CONTENT_LEFT, 362.0, right, 386.0),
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
            rect(CONTENT_LEFT, 388.0, right, 412.0),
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
            rect(CONTENT_LEFT, 418.0, right, 466.0),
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
        let x = CONTENT_LEFT + index as f32 * 106.0;
        let r = rect(x, 114.0, x + 100.0, 146.0);
        let selected = *preset == current;
        button(target, r, if selected { accent } else { panel_alt }, 9.0);
        text(
            target,
            write,
            label,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(r.left + 8.0, r.top + 8.0, r.right - 2.0, r.top + 31.0),
            if selected { on_accent } else { ink },
        )?;
    }
    let restore_rect = rect(right - 144.0, 114.0, right, 146.0);
    button(target, restore_rect, hover, 9.0);
    text(
        target,
        write,
        "Restore recommended",
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(
            restore_rect.left + 10.0,
            restore_rect.top + 9.0,
            restore_rect.right - 2.0,
            restore_rect.top + 31.0,
        ),
        ink,
    )?;

    let operations = MemoryOperationCatalog::all();
    for (index, info) in operations.iter().enumerate() {
        let y = 158.0 + index as f32 * 50.0;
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
                rect(CONTENT_LEFT + 20.0, y + 12.0, CONTENT_LEFT + 34.0, y + 32.0),
                on_accent,
            )?;
        }
        text(
            target,
            write,
            info.display_name,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(CONTENT_LEFT + 44.0, y + 6.0, right - 196.0, y + 26.0),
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
            rect(right - 190.0, y + 8.0, right - 12.0, y + 26.0),
            secondary,
        )?;
        let detail = shorten(&format!("{} {}", info.description, info.trade_off), 92);
        text(
            target,
            write,
            &detail,
            10.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(CONTENT_LEFT + 44.0, y + 25.0, right - 12.0, y + 42.0),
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
            rect(CONTENT_LEFT, 572.0, right, 596.0),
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
    let layout = settings_layout(width_for(right));
    let section = |label: &str, x: f32, y: f32, end: f32| -> Result<()> {
        text(
            target,
            write,
            label,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(x, y, end, y + 20.0),
            ink,
        )
    };

    // Left column: appearance, sign-in, notification area, diagnostics.
    section("Appearance", layout.left_x, 104.0, layout.left_right)?;
    for (index, (value, label)) in [
        (AppTheme::System, "Follow Windows"),
        (AppTheme::Light, "Light"),
        (AppTheme::Dark, "Dark"),
    ]
    .iter()
    .enumerate()
    {
        let r = layout.themes[index];
        let selected = settings.theme == *value;
        button(target, r, if selected { accent } else { panel_alt }, 8.0);
        text(
            target,
            write,
            label,
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(r.left + 8.0, r.top + 9.0, r.right - 2.0, r.top + 31.0),
            if selected { on_accent } else { ink },
        )?;
    }

    section(
        "Starting with Windows",
        layout.left_x,
        172.0,
        layout.left_right,
    )?;
    let sign_in = shell.sign_in_registered();
    button(
        target,
        layout.sign,
        if sign_in { accent } else { panel_alt },
        8.0,
    );
    text(
        target,
        write,
        if sign_in { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.sign.left + 16.0,
            layout.sign.top + 8.0,
            layout.sign.right,
            layout.sign.top + 30.0,
        ),
        if sign_in { on_accent } else { ink },
    )?;
    text(
        target,
        write,
        "Start when I sign in",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.sign.right + 8.0,
            layout.sign.top + 6.0,
            layout.left_right,
            layout.sign.top + 28.0,
        ),
        ink,
    )?;
    text(
        target,
        write,
        "On an administrator account it starts with the permissions it already asks for.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.left_x, 232.0, layout.left_right, 262.0),
        secondary,
    )?;
    let sign_note = shell.sign_in_message().unwrap_or_else(|| {
        format!(
            "The sign-in entry is {}.",
            crate::state::registered_word(sign_in)
        )
    });
    text(
        target,
        write,
        &sign_note,
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.left_x, 264.0, layout.left_right, 288.0),
        secondary,
    )?;

    section("Notification area", layout.left_x, 300.0, layout.left_right)?;
    button(
        target,
        layout.close,
        if settings.close_to_tray {
            accent
        } else {
            panel_alt
        },
        8.0,
    );
    text(
        target,
        write,
        if settings.close_to_tray { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.close.left + 16.0,
            layout.close.top + 8.0,
            layout.close.right,
            layout.close.top + 30.0,
        ),
        if settings.close_to_tray {
            on_accent
        } else {
            ink
        },
    )?;
    text(
        target,
        write,
        "Keep running when the window is closed",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.close.right + 8.0,
            layout.close.top + 4.0,
            layout.left_right,
            layout.close.top + 38.0,
        ),
        ink,
    )?;
    text(
        target,
        write,
        "Closing the window leaves the icon in the notification area.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.left_x, 360.0, layout.left_right, 388.0),
        secondary,
    )?;

    section("Diagnostics", layout.left_x, 402.0, layout.left_right)?;
    text(
        target,
        write,
        "Copies the version, the settings and the last cleanup. It contains no name, path or program list.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.left_x, 426.0, layout.left_right, 458.0),
        secondary,
    )?;
    button(target, layout.diagnostics, hover, 8.0);
    text(
        target,
        write,
        "Copy diagnostics",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.diagnostics.left + 10.0,
            layout.diagnostics.top + 8.0,
            layout.diagnostics.right - 2.0,
            layout.diagnostics.top + 30.0,
        ),
        ink,
    )?;

    // Right column: edge rail, legacy import, about.
    section("Edge rail", layout.right_x, 104.0, layout.right_right)?;
    button(
        target,
        layout.rail,
        if settings.rail_enabled {
            accent
        } else {
            panel_alt
        },
        8.0,
    );
    text(
        target,
        write,
        if settings.rail_enabled { "On" } else { "Off" },
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.rail.left + 16.0,
            layout.rail.top + 8.0,
            layout.rail.right,
            layout.rail.top + 30.0,
        ),
        if settings.rail_enabled {
            on_accent
        } else {
            ink
        },
    )?;
    text(
        target,
        write,
        "Show the edge rail",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.rail.right + 8.0,
            layout.rail.top + 6.0,
            layout.right_right,
            layout.rail.top + 28.0,
        ),
        ink,
    )?;

    let left_selected = settings.rail_edge == RailEdge::Left;
    button(
        target,
        layout.edge_left,
        if left_selected { accent } else { panel_alt },
        8.0,
    );
    button(
        target,
        layout.edge_right,
        if left_selected { panel_alt } else { accent },
        8.0,
    );
    text(
        target,
        write,
        "Left edge",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.edge_left.left + 10.0,
            layout.edge_left.top + 8.0,
            layout.edge_left.right - 2.0,
            layout.edge_left.top + 30.0,
        ),
        if left_selected { on_accent } else { ink },
    )?;
    text(
        target,
        write,
        "Right edge",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.edge_right.left + 10.0,
            layout.edge_right.top + 8.0,
            layout.edge_right.right - 2.0,
            layout.edge_right.top + 30.0,
        ),
        if left_selected { ink } else { on_accent },
    )?;

    let slider = layout.slider;
    text(
        target,
        write,
        "Rail size",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(slider.left, 212.0, layout.right_right, 232.0),
        ink,
    )?;
    let dip = shell.slider_value();
    let fraction = (dip.saturating_sub(RAIL_SIZE_MIN_DIP)) as f32
        / (RAIL_SIZE_MAX_DIP - RAIL_SIZE_MIN_DIP) as f32;
    line(
        target,
        slider.left,
        slider.top + 11.0,
        slider.right - slider.left,
        6.0,
        track,
    );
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
        rect: rect(
            knob_x - 8.0,
            slider.top + 3.0,
            knob_x + 8.0,
            slider.top + 23.0,
        ),
        radiusX: 8.0,
        radiusY: 8.0,
    };
    let _ = unsafe { target.FillRoundedRectangle(&knob, panel) };
    let _ = unsafe { target.DrawRoundedRectangle(&knob, accent, 2.0, None) };
    let size_text = format!(
        "{dip} DIP ({:.2}×) — {RAIL_SIZE_MIN_DIP}–{RAIL_SIZE_MAX_DIP}",
        dip as f32 / norlith_core::settings::RAIL_WIDTH_DIP as f32
    );
    text(
        target,
        write,
        &size_text,
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(slider.left, 270.0, layout.right_right, 291.0),
        secondary,
    )?;

    section(
        "From Windows Memory Cleaner",
        layout.right_x,
        300.0,
        layout.right_right,
    )?;
    button(target, layout.import, hover, 8.0);
    text(
        target,
        write,
        "Review what would be imported",
        11.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            layout.import.left + 10.0,
            layout.import.top + 9.0,
            layout.import.right - 2.0,
            layout.import.top + 31.0,
        ),
        ink,
    )?;
    let import_note = match (&shell.import_preview, shell.import_refusal.as_deref()) {
        (_, Some(reason)) => reason.to_string(),
        (Some(preview), None) => format!(
            "{} operation(s) found; start with Windows: {}.",
            preview.operations.len(),
            crate::state::registered_word(preview.run_at_logon)
        ),
        (None, None) => "No Windows Memory Cleaner settings were found on this PC.".to_string(),
    };
    text(
        target,
        write,
        &import_note,
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.right_x, 366.0, layout.right_right, 392.0),
        secondary,
    )?;

    section("About", layout.right_x, 402.0, layout.right_right)?;
    let version = if shell.diagnostic {
        format!("NorlithCleanerDiagnostic {}", env!("CARGO_PKG_VERSION"))
    } else {
        format!("Norlith Cleaner {}", env!("CARGO_PKG_VERSION"))
    };
    text(
        target,
        write,
        &version,
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(layout.right_x, 426.0, layout.right_right, 446.0),
        ink,
    )?;
    text(
        target,
        write,
        "A successor to WinMemoryCleaner under GPL-3.0. The original's notices are kept with it.",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.right_x, 450.0, layout.right_right, 486.0),
        secondary,
    )?;
    let settings_path = shell.settings_path.to_string_lossy();
    let path_text = format!("Settings: {settings_path}");
    text(
        target,
        write,
        &path_text,
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(layout.right_x, 490.0, layout.right_right, 530.0),
        secondary,
    )?;
    let _ = border;
    Ok(())
}

/// Where a setting control sits in the two-column Settings layout.
struct SettingsLayout {
    left_x: f32,
    left_right: f32,
    right_x: f32,
    right_right: f32,
    themes: [D2D_RECT_F; 3],
    sign: D2D_RECT_F,
    close: D2D_RECT_F,
    diagnostics: D2D_RECT_F,
    rail: D2D_RECT_F,
    edge_left: D2D_RECT_F,
    edge_right: D2D_RECT_F,
    slider: D2D_RECT_F,
    import: D2D_RECT_F,
}

fn width_for(right: f32) -> f32 {
    right + 32.0
}

fn settings_layout(width: f32) -> SettingsLayout {
    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    let gap = 20.0;
    let column = ((right - CONTENT_LEFT) - gap).max(180.0) / 2.0;
    let left_x = CONTENT_LEFT;
    let left_right = left_x + column;
    let right_x = left_right + gap;
    let right_right = right;

    let usable = column - 12.0;
    let follow = (usable * 0.46).floor();
    let light = (usable * 0.27).floor();
    let themes = [
        rect(left_x, 128.0, left_x + follow, 158.0),
        rect(
            left_x + follow + 6.0,
            128.0,
            left_x + follow + 6.0 + light,
            158.0,
        ),
        rect(left_x + follow + 12.0 + light, 128.0, left_right, 158.0),
    ];
    let edge_width = (column - 6.0) / 2.0;

    SettingsLayout {
        left_x,
        left_right,
        right_x,
        right_right,
        themes,
        sign: rect(left_x, 196.0, left_x + 84.0, 226.0),
        close: rect(left_x, 324.0, left_x + 84.0, 354.0),
        diagnostics: rect(left_x, 464.0, left_x + 140.0, 494.0),
        rail: rect(right_x, 128.0, right_x + 84.0, 158.0),
        edge_left: rect(right_x, 172.0, right_x + edge_width, 200.0),
        edge_right: rect(right_x + edge_width + 6.0, 172.0, right_right, 200.0),
        slider: rect(right_x, 236.0, right_right, 264.0),
        import: rect(right_x, 328.0, right_right, 360.0),
    }
}

/// Maps a pointer x in the rail-size slider to a DIP value.
pub fn slider_value_at(width: f32, x: f32) -> u32 {
    let slider = settings_layout(width).slider;
    let fraction = ((x - slider.left) / (slider.right - slider.left)).clamp(0.0, 1.0);
    (RAIL_SIZE_MIN_DIP as f32 + (RAIL_SIZE_MAX_DIP - RAIL_SIZE_MIN_DIP) as f32 * fraction).round()
        as u32
}

/// Returns whether a point is on the rail-size slider.
pub fn on_slider(width: f32, x: f32, y: f32) -> bool {
    let slider = settings_layout(width).slider;
    x >= slider.left - 10.0
        && x <= slider.right + 10.0
        && y >= slider.top - 8.0
        && y <= slider.bottom + 8.0
}

/// What control is under a pointer, with the current width of the window.
pub fn hit(shell: &Shell, width: f32, x: f32, y: f32) -> Option<Action> {
    let right = (width - 32.0).max(CONTENT_LEFT + 280.0);
    for (index, page) in Page::ALL.iter().enumerate() {
        let top = 124.0 + index as f32 * 52.0;
        if x >= 28.0 && x <= 220.0 && y >= top && y <= top + 44.0 {
            return Some(Action::Navigate(*page));
        }
    }

    match shell.current_page() {
        Page::Overview => {
            if x >= CONTENT_LEFT + 24.0 && x <= CONTENT_LEFT + 174.0 && y >= 274.0 && y <= 310.0 {
                return Some(Action::Clean);
            }
            if x >= CONTENT_LEFT + 186.0 && x <= CONTENT_LEFT + 304.0 && y >= 274.0 && y <= 310.0 {
                return Some(Action::Refresh);
            }
        }
        Page::Cleanup => {
            for (index, preset) in [
                CleanupPreset::Conservative,
                CleanupPreset::Custom,
                CleanupPreset::Advanced,
            ]
            .iter()
            .enumerate()
            {
                let left = CONTENT_LEFT + index as f32 * 106.0;
                if x >= left && x <= left + 100.0 && y >= 114.0 && y <= 146.0 {
                    return Some(Action::ApplyPreset(*preset));
                }
            }
            if x >= right - 144.0 && x <= right && y >= 114.0 && y <= 146.0 {
                return Some(Action::ApplyPreset(CleanupPreset::Conservative));
            }
            let operations = MemoryOperationCatalog::all();
            for (index, info) in operations.iter().enumerate() {
                let top = 158.0 + index as f32 * 50.0;
                if x >= CONTENT_LEFT && x <= right && y >= top && y <= top + 44.0 {
                    return Some(Action::ToggleOperation(info.operation));
                }
            }
        }
        Page::Settings => {
            let layout = settings_layout(width);
            let inside = |r: D2D_RECT_F| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
            for (theme, r) in [
                (AppTheme::System, layout.themes[0]),
                (AppTheme::Light, layout.themes[1]),
                (AppTheme::Dark, layout.themes[2]),
            ] {
                if inside(r) {
                    return Some(Action::SetTheme(theme));
                }
            }
            if inside(layout.sign) {
                return Some(Action::ToggleAutoStart);
            }
            if inside(layout.close) {
                return Some(Action::ToggleCloseToTray);
            }
            if inside(layout.diagnostics) {
                return Some(Action::CopyDiagnostics);
            }
            if inside(layout.import) {
                return Some(Action::ImportLegacy);
            }
            if inside(layout.rail) {
                return Some(Action::ToggleRail);
            }
            if inside(layout.edge_left) {
                return Some(Action::SetRailEdge(RailEdge::Left));
            }
            if inside(layout.edge_right) {
                return Some(Action::SetRailEdge(RailEdge::Right));
            }
            if on_slider(width, x, y) {
                return Some(Action::SetRailSize(slider_value_at(width, x)));
            }
        }
        Page::Cpu
        | Page::Memory
        | Page::Gpu
        | Page::DiscreteGpu
        | Page::Npu
        | Page::Storage
        | Page::Battery
        | Page::Network
        | Page::Schedule
        | Page::Activity
        | Page::Usage
        | Page::About => {}
    }
    None
}

/// Draws the whole window onto whatever render target is supplied.
/// Draws the window's pages on the logical canvas scaled up for the display.
pub fn draw_scaled(target: &ID2D1RenderTarget, shell: &Shell, scale: f32) {
    let matrix = Matrix3x2 {
        m11: scale,
        m12: 0.0,
        m21: 0.0,
        m22: scale,
        m31: 0.0,
        m32: 0.0,
    };
    unsafe {
        target.SetTransform(&matrix);
    }
    draw(target, shell, WIDTH, HEIGHT);
    let identity = Matrix3x2::identity();
    unsafe {
        target.SetTransform(&identity);
    }
}

pub fn draw(target: &ID2D1RenderTarget, shell: &Shell, width: f32, height: f32) {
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

fn rounded(left: f32, top: f32, width: f32, height: f32, radius: f32) -> D2D1_ROUNDED_RECT {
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
