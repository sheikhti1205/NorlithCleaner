//! Cleanup page: operation selection, preview estimates and the last real receipt.

use norlith_core::cleanup_plan::{risk_label, CleanupPreviewRow, CleanupReceipt};
use norlith_core::memory::MemoryDisplay;
use norlith_core::operations::{
    CleanupPreset, CleanupPresetCatalog, MemoryOperation, MemoryOperationCatalog, OperationRisk,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::state::PageCommand;
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::Icon;
use crate::ui::motion;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, height, inset, rect, segment_rect, width, ButtonKind, Canvas, ChipTone,
};

use super::{
    add_hit, clip_rect, command_hit, draw_card_title, draw_command_button_icon, draw_message,
    draw_page_heading, page_header_layout, screen_rect, with_card_entrance, Action, HitRegion,
    PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const PRESET_LABELS: [&str; 3] = ["Conservative", "Advanced", "Custom"];
const OPERATION_FOCUS: [FocusId; 8] = [
    FocusId::new("cleanup-operation-0"),
    FocusId::new("cleanup-operation-1"),
    FocusId::new("cleanup-operation-2"),
    FocusId::new("cleanup-operation-3"),
    FocusId::new("cleanup-operation-4"),
    FocusId::new("cleanup-operation-5"),
    FocusId::new("cleanup-operation-6"),
    FocusId::new("cleanup-operation-7"),
];
const PRESET_FOCUS: FocusId = FocusId::new("cleanup-preset");
const START_FOCUS: FocusId = FocusId::new("cleanup-start");

const OPERATION_ROW_HEIGHT: f32 = 143.0;
const PREVIEW_ROW_HEIGHT: f32 = 90.0;
const RECEIPT_ROW_HEIGHT: f32 = 34.0;

/// Measured content-space geometry of the Cleanup page.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanupLayout {
    pub header: D2D_RECT_F,
    pub controls_card: D2D_RECT_F,
    pub controls_title: D2D_RECT_F,
    pub preset: D2D_RECT_F,
    pub status: D2D_RECT_F,
    pub start: D2D_RECT_F,
    pub operations_card: D2D_RECT_F,
    pub operations_title: D2D_RECT_F,
    pub operations_subtitle: D2D_RECT_F,
    pub operation_rows: Vec<D2D_RECT_F>,
    pub preview_card: D2D_RECT_F,
    pub preview_title: D2D_RECT_F,
    pub preview_subtitle: D2D_RECT_F,
    pub preview_rows: Vec<D2D_RECT_F>,
    pub preview_message: Option<D2D_RECT_F>,
    pub receipt_card: D2D_RECT_F,
    pub receipt_title: D2D_RECT_F,
    pub receipt_summary: Option<D2D_RECT_F>,
    pub receipt_rows: Vec<D2D_RECT_F>,
    pub receipt_message: Option<D2D_RECT_F>,
    pub content_height: f32,
}

/// Lays out the Cleanup page for a content width, preview rows and receipt rows.
pub fn layout_for(width: f32, preview_count: usize, receipt_count: Option<usize>) -> CleanupLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;

    let wide_controls = width >= 420.0;
    let controls_height = if wide_controls { 148.0 } else { 196.0 };
    let controls_card = rect(0.0, y, width, y + controls_height);
    let controls_left = SPACE_4.min(width);
    let controls_right = (width - SPACE_4).max(controls_left);
    let controls_title = rect(controls_left, y + 16.0, controls_right, y + 38.0);
    let preset = rect(controls_left, y + 48.0, controls_right, y + 80.0);
    let (status, start) = if wide_controls {
        let button_width = 160.0_f32.min((controls_right - controls_left).max(0.0));
        let start_left = (controls_right - button_width).max(controls_left);
        let start = rect(start_left, y + 90.0, controls_right, y + 126.0);
        let status_right = (start_left - SPACE_3).max(controls_left);
        let status = rect(controls_left, y + 92.0, status_right, y + 130.0);
        (status, start)
    } else {
        let status = rect(controls_left, y + 92.0, controls_right, y + 130.0);
        let start = rect(controls_left, y + 144.0, controls_right, y + 180.0);
        (status, start)
    };
    y = controls_card.bottom + SECTION_GAP;

    let operations_card = rect(
        0.0,
        y,
        width,
        y + 56.0 + 8.0 * OPERATION_ROW_HEIGHT + SPACE_4,
    );
    let operations_title = rect(controls_left, y + 16.0, controls_right, y + 38.0);
    let operations_subtitle = rect(controls_left, y + 38.0, controls_right, y + 54.0);
    let rows_top = y + 56.0;
    let mut operation_rows = Vec::with_capacity(MemoryOperation::ALL.len());
    for index in 0..MemoryOperation::ALL.len() {
        let top = rows_top + index as f32 * OPERATION_ROW_HEIGHT;
        operation_rows.push(rect(
            SPACE_2,
            top,
            (width - SPACE_2).max(SPACE_2),
            top + OPERATION_ROW_HEIGHT,
        ));
    }
    y = operations_card.bottom + SECTION_GAP;

    let preview_body_top = y + 64.0;
    let preview_rows: Vec<D2D_RECT_F> = (0..preview_count)
        .map(|index| {
            let top = preview_body_top + index as f32 * PREVIEW_ROW_HEIGHT;
            rect(controls_left, top, controls_right, top + PREVIEW_ROW_HEIGHT)
        })
        .collect();
    let preview_message = if preview_count == 0 {
        Some(rect(
            controls_left,
            preview_body_top,
            controls_right,
            preview_body_top + 44.0,
        ))
    } else {
        None
    };
    let preview_body_bottom = preview_message
        .map(|bounds| bounds.bottom)
        .or_else(|| preview_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(preview_body_top);
    let preview_card = rect(0.0, y, width, preview_body_bottom + SPACE_4);
    let preview_title = rect(controls_left, y + 16.0, controls_right, y + 38.0);
    let preview_subtitle = rect(controls_left, y + 40.0, controls_right, y + 56.0);
    y = preview_card.bottom + SECTION_GAP;

    let receipt_body_top = if receipt_count.is_some() {
        y + 84.0
    } else {
        y + 60.0
    };
    let receipt_summary = if receipt_count.is_some() {
        Some(rect(controls_left, y + 48.0, controls_right, y + 70.0))
    } else {
        None
    };
    let receipt_rows_count = receipt_count.unwrap_or(0);
    let receipt_rows: Vec<D2D_RECT_F> = (0..receipt_rows_count)
        .map(|index| {
            let top = receipt_body_top + index as f32 * RECEIPT_ROW_HEIGHT;
            rect(controls_left, top, controls_right, top + RECEIPT_ROW_HEIGHT)
        })
        .collect();
    let receipt_message = if receipt_count.is_none() || receipt_rows_count == 0 {
        Some(rect(
            controls_left,
            receipt_body_top,
            controls_right,
            receipt_body_top + 44.0,
        ))
    } else {
        None
    };
    let receipt_body_bottom = receipt_message
        .map(|bounds| bounds.bottom)
        .or_else(|| receipt_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(receipt_body_top);
    let receipt_card = rect(0.0, y, width, receipt_body_bottom + SPACE_4);
    let receipt_title = rect(controls_left, y + 16.0, controls_right, y + 38.0);
    let content_height = receipt_card.bottom + BOTTOM_PADDING;

    CleanupLayout {
        header,
        controls_card,
        controls_title,
        preset,
        status,
        start,
        operations_card,
        operations_title,
        operations_subtitle,
        operation_rows,
        preview_card,
        preview_title,
        preview_subtitle,
        preview_rows,
        preview_message,
        receipt_card,
        receipt_title,
        receipt_summary,
        receipt_rows,
        receipt_message,
        content_height,
    }
}

/// Measures the Cleanup page from the shell's current state.
pub fn layout(context: &PageContext<'_>) -> CleanupLayout {
    let preview = context.shell.cleanup_preview();
    let receipt_rows = context
        .shell
        .latest_receipt()
        .map(|receipt| receipt.rows.len());
    layout_for(context.content_width, preview.len(), receipt_rows)
}

fn start_enabled(context: &PageContext<'_>) -> bool {
    !context.shell.is_running()
        && context.shell.cleanup_refusal.is_none()
        && !context.shell.current_settings().operations.is_empty()
}

/// Interactive regions returned by the Cleanup page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = Vec::new();
    let preset_screen = screen_rect(context.viewport, measured.preset, context.scroll_offset);
    for index in 0..PRESET_LABELS.len() {
        if let Some(segment) = segment_rect(preset_screen, index, PRESET_LABELS.len()) {
            if let Some(bounds) = clip_rect(segment, context.viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: Action::Command(PageCommand::ApplyPreset(index)),
                    focus: Some(PRESET_FOCUS),
                });
            }
        }
    }
    for (index, row) in measured.operation_rows.iter().enumerate() {
        if let Some(focus) = OPERATION_FOCUS.get(index).copied() {
            add_hit(
                &mut hits,
                context,
                *row,
                Action::Command(PageCommand::ToggleOperation(index)),
                Some(focus),
            );
        }
    }
    command_hit(
        &mut hits,
        context,
        measured.start,
        Action::Command(PageCommand::StartCleanup),
        Some(START_FOCUS),
        start_enabled(context),
    );
    hits
}

fn operation_toggle_bounds(row: D2D_RECT_F) -> D2D_RECT_F {
    let toggle_width = 44.0_f32.min(width(row));
    rect(
        row.right - SPACE_3 - toggle_width,
        row.top + (height(row) - 24.0) * 0.5,
        row.right - SPACE_3,
        row.top + (height(row) + 24.0) * 0.5,
    )
}

fn risk_tone(risk: OperationRisk) -> ChipTone {
    match risk {
        OperationRisk::Low => ChipTone::Success,
        OperationRisk::Moderate => ChipTone::Warning,
        OperationRisk::High => ChipTone::Danger,
    }
}

fn preset_index(preset: CleanupPreset) -> usize {
    match preset {
        CleanupPreset::Conservative => 0,
        CleanupPreset::Advanced => 1,
        CleanupPreset::Custom => 2,
    }
}

fn format_signed_change(change: i64) -> String {
    if change >= 0 {
        format!("+{}", MemoryDisplay::format_bytes(change as u64))
    } else {
        format!("-{}", MemoryDisplay::format_bytes(change.unsigned_abs()))
    }
}

fn draw_controls(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CleanupLayout,
    settings_operations: &[MemoryOperation],
) {
    let card = screen_rect(
        context.viewport,
        layout.controls_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        layout.controls_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Sliders, title, "Cleanup selection");

    let preset_bounds = screen_rect(context.viewport, layout.preset, context.scroll_offset);
    let selected_preset = preset_index(CleanupPresetCatalog::name_for(settings_operations));
    let hovered_preset = (0..PRESET_LABELS.len())
        .find(|index| context.hover == Some(Action::Command(PageCommand::ApplyPreset(*index))));
    let key = PRESET_FOCUS.as_str();
    let preset_pill = context
        .motion
        .control_spring(key, selected_preset as f32, context.now_ms);
    canvas.segmented(
        preset_bounds,
        &PRESET_LABELS,
        selected_preset,
        Some(preset_pill),
        hovered_preset,
    );
    if context.focused == Some(PRESET_FOCUS) {
        canvas.focus_ring(preset_bounds, RADIUS_CONTROL);
    }

    let status_bounds = screen_rect(context.viewport, layout.status, context.scroll_offset);
    let status_text = if let Some(reason) = context.shell.cleanup_refusal.as_deref() {
        reason.to_string()
    } else if context.shell.is_running() {
        "Cleanup is running.".to_string()
    } else if context.shell.status_text().trim().is_empty() {
        format!("{} operations selected.", settings_operations.len())
    } else {
        context.shell.status_text()
    };
    draw_message(
        canvas,
        status_bounds,
        &status_text,
        context.shell.cleanup_refusal.is_some(),
    );

    let enabled = start_enabled(context);
    let label = if context.shell.is_running() {
        "Running..."
    } else {
        "Start cleanup"
    };
    draw_command_button_icon(
        canvas,
        context,
        layout.start,
        Icon::Play,
        label,
        ButtonKind::Primary,
        Action::Command(PageCommand::StartCleanup),
        Some(START_FOCUS),
        enabled,
    );
    if context.shell.is_running() && !context.motion.reduced() {
        let progress = crate::host::clamp_alpha(
            context
                .motion
                .sample(motion::BUSY, context.now_ms)
                .unwrap_or(1.0),
        );
        if progress > 0.0 {
            let card = screen_rect(
                context.viewport,
                layout.controls_card,
                context.scroll_offset,
            );
            let left = card.left + SPACE_4;
            let right = (card.right - SPACE_4).max(left);
            let top = (card.bottom - 10.0).max(card.top);
            let track = rect(left, top, right, top + 4.0);
            let span = width(track).max(0.0);
            let segment_width = (span * 0.24 * progress).max(1.0).min(span);
            let travel = (span - segment_width).max(0.0);
            let phase = (context.now_ms % 900) as f32 / 900.0;
            let segment_left = left + travel * phase;
            let segment = rect(segment_left, top, segment_left + segment_width, top + 4.0);
            let _ = crate::host::paint_with_alpha(canvas.target, track, progress, || {
                canvas.fill_round(track, 2.0, brush_ref(&canvas.brushes.track));
                canvas.fill_round(segment, 2.0, brush_ref(&canvas.brushes.accent));
                Ok(())
            });
        }
    }
}

fn draw_operations(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CleanupLayout,
    settings_operations: &[MemoryOperation],
) {
    let card = screen_rect(
        context.viewport,
        layout.operations_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        layout.operations_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Cleanup, title, "Operations");
    let subtitle = screen_rect(
        context.viewport,
        layout.operations_subtitle,
        context.scroll_offset,
    );
    canvas.text_small(
        "Choose what Clean runs. Every operation lists its cost.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );

    for (index, operation) in MemoryOperation::ALL.iter().copied().enumerate() {
        let Some(row) = layout.operation_rows.get(index).copied() else {
            continue;
        };
        let selected = settings_operations.contains(&operation);
        let action = Action::Command(PageCommand::ToggleOperation(index));
        let focus = OPERATION_FOCUS.get(index).copied();
        let focused = focus.is_some_and(|id| Some(id) == context.focused);
        let row_bounds = screen_rect(context.viewport, row, context.scroll_offset);
        if context.hover == Some(action) {
            canvas.fill_round(
                row_bounds,
                RADIUS_SMALL,
                brush_ref(&canvas.brushes.card_hover),
            );
        }
        if focused {
            canvas.focus_ring(inset(row_bounds, SPACE_1, 1.0), RADIUS_SMALL);
        }

        let info = MemoryOperationCatalog::get_info(operation);
        let toggle = screen_rect(
            context.viewport,
            operation_toggle_bounds(row),
            context.scroll_offset,
        );
        let target = if selected { 1.0 } else { 0.0 };
        let thumb = match focus {
            Some(id) => context
                .motion
                .control_spring(id.as_str(), target, context.now_ms),
            None => target,
        };
        canvas.toggle(toggle, selected, thumb, focused);

        let inner_left = row_bounds.left + SPACE_3;
        let inner_right = (toggle.left - SPACE_3).max(inner_left);
        let line_one = rect(
            inner_left,
            row_bounds.top + 8.0,
            inner_right,
            row_bounds.top + 26.0,
        );
        let tone = risk_tone(info.risk);
        let risk_text = format!("{} risk", risk_label(info.risk));
        let chip_width = charts::badge_width(&risk_text).min(width(line_one));
        let chip_bounds = rect(
            line_one.right - chip_width,
            line_one.top,
            line_one.right,
            line_one.top + 18.0,
        );
        let name_width = (chip_bounds.left - SPACE_2 - line_one.left).max(0.0);
        if name_width > 0.0 {
            let name_bounds = rect(
                line_one.left,
                line_one.top,
                line_one.left + name_width,
                line_one.bottom,
            );
            canvas.text_small(
                &charts::fit_text(info.display_name, width(name_bounds), TYPE_SMALL),
                name_bounds,
                brush_ref(&canvas.brushes.ink),
            );
        }
        if width(chip_bounds) > 0.0 {
            canvas.chip(chip_bounds, &risk_text, tone);
        }

        let description = rect(
            inner_left,
            row_bounds.top + 27.0,
            inner_right,
            row_bounds.top + 75.0,
        );
        let desc_chars = ((width(description) / (TYPE_SMALL * 0.60)).floor() as usize).max(8);
        for (line_index, line) in charts::wrap_lines(info.description, desc_chars, 3)
            .iter()
            .enumerate()
        {
            let top = description.top + line_index as f32 * 16.0;
            canvas.text_small(
                &charts::fit_text(line, width(description), TYPE_SMALL),
                rect(description.left, top, description.right, top + 16.0),
                brush_ref(&canvas.brushes.muted),
            );
        }
        let trade_off = rect(
            inner_left,
            row_bounds.top + 77.0,
            inner_right,
            row_bounds.top + 137.0,
        );
        let trade_chars = ((width(trade_off) / (TYPE_CAPTION * 0.60)).floor() as usize).max(8);
        for (line_index, line) in charts::wrap_lines(info.trade_off, trade_chars, 4)
            .iter()
            .enumerate()
        {
            let top = trade_off.top + line_index as f32 * 15.0;
            canvas.text_caption(
                &charts::fit_text(line, width(trade_off), TYPE_CAPTION),
                rect(trade_off.left, top, trade_off.right, top + 15.0),
                brush_ref(&canvas.brushes.muted),
            );
        }
        let divider_y = row_bounds.bottom;
        canvas.line(
            row_bounds.left + SPACE_3,
            divider_y,
            row_bounds.right - SPACE_3,
            divider_y,
            1.0,
            brush_ref(&canvas.brushes.border),
        );
    }
}

fn preview_estimate_label(row: &CleanupPreviewRow) -> (String, ChipTone) {
    match row.estimated_reclaim_bytes {
        Some(bytes) => (
            format!("Estimate: {}", MemoryDisplay::format_bytes(bytes)),
            ChipTone::Accent,
        ),
        None => ("Unavailable".to_string(), ChipTone::Danger),
    }
}

fn draw_preview_rows(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CleanupLayout,
    preview: &[CleanupPreviewRow],
) {
    if preview.is_empty() {
        if let Some(message) = layout.preview_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                "Select at least one operation to preview its estimate.",
                false,
            );
        }
        return;
    }
    for (row, bounds) in preview.iter().zip(layout.preview_rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        let line_one = rect(
            row_bounds.left,
            row_bounds.top + 5.0,
            row_bounds.right,
            row_bounds.top + 23.0,
        );
        let (estimate, tone) = preview_estimate_label(row);
        let chip_width = charts::badge_width(&estimate).min(width(line_one));
        let chip_bounds = rect(
            line_one.right - chip_width,
            line_one.top,
            line_one.right,
            line_one.top + 18.0,
        );
        let label_right = (chip_bounds.left - SPACE_2).max(line_one.left);
        let label_bounds = rect(line_one.left, line_one.top, label_right, line_one.bottom);
        canvas.text_small(
            &charts::fit_text(row.label, width(label_bounds), TYPE_SMALL),
            label_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        if width(chip_bounds) > 0.0 {
            canvas.chip(chip_bounds, &estimate, tone);
        }
        let line_two = rect(
            row_bounds.left,
            row_bounds.top + 25.0,
            row_bounds.right,
            row_bounds.top + 85.0,
        );
        let unavailable = row.estimated_reclaim_bytes.is_none();
        let detail = if unavailable {
            format!(
                "Unavailable: {}",
                row.estimate_reason.unwrap_or("no estimate is available.")
            )
        } else {
            row.impact.to_string()
        };
        let detail_chars = ((width(line_two) / (TYPE_CAPTION * 0.58)).floor() as usize).max(8);
        for (line_index, line) in charts::wrap_lines(&detail, detail_chars, 4)
            .iter()
            .enumerate()
        {
            let top = line_two.top + line_index as f32 * 15.0;
            canvas.text_caption(
                &charts::fit_text(line, width(line_two), TYPE_CAPTION),
                rect(line_two.left, top, line_two.right, top + 15.0),
                if unavailable {
                    brush_ref(&canvas.brushes.amber)
                } else {
                    brush_ref(&canvas.brushes.muted)
                },
            );
        }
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

fn draw_receipt(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CleanupLayout,
    receipt: Option<&CleanupReceipt>,
) {
    let progress = crate::host::clamp_alpha(
        context
            .motion
            .sample(motion::RESULT, context.now_ms)
            .unwrap_or(1.0),
    );
    let card = screen_rect(context.viewport, layout.receipt_card, context.scroll_offset);
    let _ = crate::host::paint_with_alpha(canvas.target, card, progress, || {
        draw_receipt_body(canvas, context, layout, receipt);
        Ok(())
    });
}

fn draw_receipt_body(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CleanupLayout,
    receipt: Option<&CleanupReceipt>,
) {
    let card = screen_rect(context.viewport, layout.receipt_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        layout.receipt_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Check, title, "Last receipt");
    let Some(receipt) = receipt else {
        if let Some(message) = layout.receipt_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                "No cleanup has run yet. A receipt appears here after a real cleanup completes.",
                false,
            );
        }
        return;
    };
    if let Some(summary) = layout.receipt_summary {
        let summary_bounds = screen_rect(context.viewport, summary, context.scroll_offset);
        let total = receipt.succeeded_count + receipt.failed_count;
        let summary_text = format!(
            "{} of {} operations succeeded, {} failed; available memory {}, elapsed {:.0} ms.",
            receipt.succeeded_count,
            total,
            receipt.failed_count,
            format_signed_change(receipt.available_change_bytes),
            receipt.elapsed.as_millis()
        );
        let number = crate::host::clamp_alpha(
            context
                .motion
                .sample(motion::NUMBER, context.now_ms)
                .unwrap_or(1.0),
        );
        let rise = (1.0 - number) * 4.0;
        let summary_bounds = rect(
            summary_bounds.left,
            summary_bounds.top + rise,
            summary_bounds.right,
            summary_bounds.bottom + rise,
        );
        let _ = crate::host::paint_with_alpha(canvas.target, summary_bounds, number, || {
            canvas.text_small(
                &charts::fit_text(&summary_text, width(summary_bounds), TYPE_SMALL),
                summary_bounds,
                brush_ref(&canvas.brushes.muted),
            );
            Ok(())
        });
    }
    if receipt.rows.is_empty() {
        if let Some(message) = layout.receipt_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                "No operations were recorded.",
                false,
            );
        }
        return;
    }
    for (row, bounds) in receipt.rows.iter().zip(layout.receipt_rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        let outcome = if row.succeeded {
            format!("succeeded in {} ms", row.duration.as_millis())
        } else {
            let mut text = format!("failed in {} ms", row.duration.as_millis());
            if let Some(message) = row.failure_message.as_deref().map(str::trim) {
                if !message.is_empty() {
                    text.push_str(": ");
                    text.push_str(message);
                }
            }
            if row.native_error_code != 0 {
                text.push_str(&format!(" (error {})", row.native_error_code));
            }
            text
        };
        let icon_width = 22.0_f32.min(width(row_bounds));
        let icon_bounds = rect(
            row_bounds.left,
            row_bounds.top + 2.0,
            row_bounds.left + icon_width,
            row_bounds.top + 24.0,
        );
        canvas.icon_chip(
            icon_bounds,
            if row.succeeded {
                Icon::Check
            } else {
                Icon::Cross
            },
            if row.succeeded {
                ChipTone::Success
            } else {
                ChipTone::Danger
            },
        );
        let text_left = icon_bounds.right + SPACE_2;
        let text_bounds = rect(
            text_left,
            row_bounds.top + 3.0,
            row_bounds.right,
            row_bounds.top + 23.0,
        );
        let line = format!("{}: {}", row.display_name, outcome);
        canvas.text_small(
            &charts::fit_text(&line, width(text_bounds), TYPE_SMALL),
            text_bounds,
            if row.succeeded {
                brush_ref(&canvas.brushes.ink)
            } else {
                brush_ref(&canvas.brushes.rose)
            },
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

/// Paints the Cleanup page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    let settings = context.shell.current_settings();
    let preview = context.shell.cleanup_preview();
    let receipt = context.shell.latest_receipt();
    draw_page_heading(canvas, context);

    with_card_entrance(
        canvas,
        context,
        0,
        measured.controls_card,
        |canvas, context| {
            draw_controls(canvas, context, &measured, &settings.operations);
        },
    );
    with_card_entrance(
        canvas,
        context,
        1,
        measured.operations_card,
        |canvas, context| {
            draw_operations(canvas, context, &measured, &settings.operations);
        },
    );

    with_card_entrance(
        canvas,
        context,
        2,
        measured.preview_card,
        |canvas, context| {
            let preview_card = screen_rect(
                context.viewport,
                measured.preview_card,
                context.scroll_offset,
            );
            canvas.card(preview_card);
            let preview_title = screen_rect(
                context.viewport,
                measured.preview_title,
                context.scroll_offset,
            );
            draw_card_title(canvas, Icon::Search, preview_title, "Cleanup preview");
            let preview_subtitle = screen_rect(
                context.viewport,
                measured.preview_subtitle,
                context.scroll_offset,
            );
            canvas.text_caption(
                "Estimate uses the latest memory snapshot; unavailable estimates name the reason.",
                preview_subtitle,
                brush_ref(&canvas.brushes.muted),
            );
            draw_preview_rows(canvas, context, &measured, &preview);
        },
    );

    with_card_entrance(
        canvas,
        context,
        3,
        measured.receipt_card,
        |canvas, context| {
            draw_receipt(canvas, context, &measured, receipt.as_ref());
        },
    );

    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_layout_stacks_sections_and_reaches_bottom_padding() {
        let layout = layout_for(720.0, 3, Some(2));
        assert!(layout.controls_card.bottom <= layout.operations_card.top);
        assert!(layout.operations_card.bottom <= layout.preview_card.top);
        assert!(layout.preview_card.bottom <= layout.receipt_card.top);
        assert_eq!(layout.operation_rows.len(), MemoryOperation::ALL.len());
        assert_eq!(layout.preview_rows.len(), 3);
        assert_eq!(layout.receipt_rows.len(), 2);
        assert!(layout.content_height > layout.receipt_card.bottom);
        let last = layout.receipt_rows.last().expect("receipt row");
        assert!(last.bottom <= layout.receipt_card.bottom);
    }

    #[test]
    fn cleanup_layout_stacks_narrow_controls_and_handles_empty_lists() {
        let layout = layout_for(300.0, 0, None);
        assert!(layout.start.top > layout.status.top);
        assert!(layout.start.bottom <= layout.controls_card.bottom);
        assert!(layout.preview_message.is_some());
        assert!(layout.receipt_message.is_some());
        assert!(layout.receipt_summary.is_none());
        for row in &layout.operation_rows {
            assert!(row.left >= 0.0);
            assert!(row.right <= 300.0 + 1e-3);
        }
    }

    #[test]
    fn preset_choices_map_to_segment_indices() {
        assert_eq!(preset_index(CleanupPreset::Conservative), 0);
        assert_eq!(preset_index(CleanupPreset::Advanced), 1);
        assert_eq!(preset_index(CleanupPreset::Custom), 2);
        for index in 0..MemoryOperation::ALL.len() {
            assert_eq!(MemoryOperation::ALL[index].order(), index);
        }
    }

    #[test]
    fn risk_tones_distinguish_low_moderate_and_high() {
        assert_eq!(risk_tone(OperationRisk::Low), ChipTone::Success);
        assert_eq!(risk_tone(OperationRisk::Moderate), ChipTone::Warning);
        assert_eq!(risk_tone(OperationRisk::High), ChipTone::Danger);
    }
}
