//! Shared modal dialogs: confirmation, receipt, export and alert surfaces.
//!
//! Pure state and hit rules live here so pages and the host can open, trap and
//! dismiss the same dialog without duplicating behavior. Painting uses the
//! shared `ui::widgets` canvas and tokens.

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use norlith_core::motion::Easing;

use crate::ui::charts;
use crate::ui::focus::{FocusId, FocusState, OverlayKind};
use crate::ui::icons::Icon;
use crate::ui::motion::{self, MotionState};
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_DIALOG, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5, TYPE_CAPTION,
    TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, contains, height, inset, rect, width, ButtonKind, ButtonVisual, Canvas,
};

/// Focus ids shared by every dialog surface.
pub const DIALOG_CONFIRM_ID: FocusId = FocusId::new("dialog-confirm");
pub const DIALOG_CANCEL_ID: FocusId = FocusId::new("dialog-cancel");
pub const DIALOG_CLOSE_ID: FocusId = FocusId::new("dialog-close");
/// Identifier of the current "what's new" notice, persisted once seen.
pub const WHATS_NEW_ID: &str = "2026-12-27";

/// What the modal is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Confirmation,
    Receipt,
    Export,
    Alert,
}

/// What the user chose, or how the modal was dismissed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogChoice {
    Confirm,
    Cancel,
    Dismiss,
}

/// How a modal was closed without pressing one of its labelled buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogCloseReason {
    Outside,
    CloseButton,
    Escape,
}

/// One modal's text and button set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub kind: DialogKind,
    pub title: String,
    pub body: String,
    pub detail_lines: Vec<String>,
    pub confirm_label: Option<String>,
    pub cancel_label: Option<String>,
    pub destructive: bool,
}

impl Dialog {
    /// A confirmation with a destructive or ordinary confirm button.
    pub fn confirmation(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        destructive: bool,
    ) -> Self {
        Self {
            kind: DialogKind::Confirmation,
            title: title.into(),
            body: body.into(),
            detail_lines: Vec::new(),
            confirm_label: Some(confirm_label.into()),
            cancel_label: Some("Cancel".to_string()),
            destructive,
        }
    }

    /// A read-only receipt after a completed operation.
    pub fn receipt(
        title: impl Into<String>,
        body: impl Into<String>,
        detail_lines: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            kind: DialogKind::Receipt,
            title: title.into(),
            body: body.into(),
            detail_lines: detail_lines.into_iter().collect(),
            confirm_label: Some("Done".to_string()),
            cancel_label: None,
            destructive: false,
        }
    }

    /// A local export prompt with its report details listed.
    pub fn export(
        title: impl Into<String>,
        body: impl Into<String>,
        detail_lines: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            kind: DialogKind::Export,
            title: title.into(),
            body: body.into(),
            detail_lines: detail_lines.into_iter().collect(),
            confirm_label: Some("Export".to_string()),
            cancel_label: Some("Cancel".to_string()),
            destructive: false,
        }
    }

    /// An alert with one acknowledgement button.
    pub fn alert(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            kind: DialogKind::Alert,
            title: title.into(),
            body: body.into(),
            detail_lines: Vec::new(),
            confirm_label: Some("OK".to_string()),
            cancel_label: None,
            destructive: false,
        }
    }

    /// The first-launch onboarding popup. It explains the main surfaces and
    /// starts with real controls on Overview; it changes no machine state.
    pub fn onboarding() -> Self {
        Self {
            kind: DialogKind::Alert,
            title: "Welcome to Norlith Cleaner".to_string(),
            body: "See memory, CPU, storage, battery and network in one place, review a cleanup before it runs, and check what changed in Activity. Nothing runs until you choose it.".to_string(),
            detail_lines: vec![
                "Overview shows current readings and the apps using the most memory.".to_string(),
                "Cleanup always shows a preview first; Run cleanup is a separate step.".to_string(),
                "Settings lets you change appearance, charts, the edge rail, alerts, schedules and stored history at any time.".to_string(),
            ],
            confirm_label: Some("Continue".to_string()),
            cancel_label: Some("Skip".to_string()),
            destructive: false,
        }
    }

    /// The short "what's new" notice shown once after an update. It can be
    /// replayed later from About.
    pub fn whats_new() -> Self {
        Self {
            kind: DialogKind::Alert,
            title: "What's new in Norlith Cleaner".to_string(),
            body: "This update changes chart defaults, history controls and the first launch. You can reopen this notice from About.".to_string(),
            detail_lines: vec![
                "Charts start with 1 minute Live and 320 DIP height; Settings → Charts picks Left, Center or Right alignment."
                    .to_string(),
                "1M now follows the calendar month, and memory or percentage charts no longer dip below zero."
                    .to_string(),
                "Settings → Data & maintenance keeps all reading history by default; choose 1 year, 6 months or 3 months there."
                    .to_string(),
            ],
            confirm_label: Some("Got it".to_string()),
            cancel_label: Some("Open chart settings".to_string()),
            destructive: false,
        }
    }

    /// The onboarding step that asks how long recorded reading history is kept.
    /// Keeping everything is the default; the alternative opens Settings where
    /// the full choice lives.
    pub fn retention_question() -> Self {
        Self {
            kind: DialogKind::Alert,
            title: "Keep reading history?".to_string(),
            body: "Norlith Cleaner stores your readings on this PC. Keep all history by default, or choose a shorter window later in Settings \u{2192} Data & maintenance.".to_string(),
            detail_lines: vec![
                "Keeping everything is the default; nothing is deleted unless you pick a shorter window."
                    .to_string(),
                "Cleanup receipts and usage history stay separate and have their own clear controls."
                    .to_string(),
            ],
            confirm_label: Some("Keep all history".to_string()),
            cancel_label: Some("Change in Settings".to_string()),
            destructive: false,
        }
    }

    pub fn has_confirm(&self) -> bool {
        self.confirm_label.is_some()
    }

    pub fn has_cancel(&self) -> bool {
        self.cancel_label.is_some()
    }
}

/// Focus order inside a modal. The overlay trap keeps focus on these ids.
pub fn focus_order(dialog: &Dialog) -> Vec<FocusId> {
    let mut order = Vec::with_capacity(3);
    if dialog.has_confirm() {
        order.push(DIALOG_CONFIRM_ID);
    }
    if dialog.has_cancel() {
        order.push(DIALOG_CANCEL_ID);
    }
    order.push(DIALOG_CLOSE_ID);
    order
}

/// Opens a dialog overlay in the focus state, capturing keyboard and pointer.
pub fn open_focus(focus: &mut FocusState, dialog: &Dialog) -> bool {
    focus.open_overlay(OverlayKind::Dialog, focus_order(dialog))
}

/// Closes the top dialog overlay and restores the focus it replaced.
pub fn close_focus(focus: &mut FocusState) -> Option<FocusId> {
    focus.close_overlay_of(OverlayKind::Dialog)
}

/// Closes the dialog overlay, installs a rebuilt base focus order and restores
/// the previously focused control when that control still exists.
pub fn restore_focus(
    focus: &mut FocusState,
    base_order: impl IntoIterator<Item = FocusId>,
) -> Option<FocusId> {
    let restored = close_focus(focus);
    focus.set_order(base_order);
    if let Some(id) = restored {
        if focus.focus(id) {
            return Some(id);
        }
    }
    focus.active()
}

/// Outcome of dismissing a modal with outside click, X or Escape.
pub fn close_choice(dialog: &Dialog, reason: DialogCloseReason) -> DialogChoice {
    match reason {
        DialogCloseReason::Outside | DialogCloseReason::CloseButton | DialogCloseReason::Escape => {
            if dialog.destructive {
                DialogChoice::Cancel
            } else {
                DialogChoice::Dismiss
            }
        }
    }
}

/// Where a pointer landed inside or around an open modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogHit {
    Confirm,
    Cancel,
    Close,
    Inside,
    Outside,
}

/// Measured rectangles for one dialog in window bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DialogLayout {
    pub bounds: D2D_RECT_F,
    pub close_button: D2D_RECT_F,
    pub confirm_button: D2D_RECT_F,
    pub cancel_button: D2D_RECT_F,
}

impl DialogLayout {
    pub fn hit(&self, x: f32, y: f32) -> DialogHit {
        if contains(self.close_button, x, y) {
            return DialogHit::Close;
        }
        if contains(self.confirm_button, x, y) {
            return DialogHit::Confirm;
        }
        if contains(self.cancel_button, x, y) {
            return DialogHit::Cancel;
        }
        if contains(self.bounds, x, y) {
            DialogHit::Inside
        } else {
            DialogHit::Outside
        }
    }
}

/// Wraps one dialog message while preserving explicit line breaks between
/// paragraphs, such as several health alerts joined with newlines.
fn wrap_dialog_paragraphs(value: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in value.split('\n') {
        if paragraph.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.extend(charts::wrap_lines(paragraph, max_chars, max_lines));
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Wraps dialog body text to the modal's inner width so the layout reserves
/// the same number of lines the painter draws.
fn dialog_body_lines(dialog: &Dialog, dialog_width: f32) -> Vec<String> {
    let inner = (dialog_width - SPACE_5 * 2.0).max(40.0);
    let max_chars = charts::chars_for_width(inner, TYPE_SMALL * 0.68).max(8);
    wrap_dialog_paragraphs(&dialog.body, max_chars, 24)
}

/// Wraps each dialog detail line (for example a long executable path) to the
/// modal's inner width.
fn dialog_detail_lines(dialog: &Dialog, dialog_width: f32) -> Vec<String> {
    let inner = (dialog_width - SPACE_5 * 2.0).max(40.0);
    let max_chars = charts::chars_for_width(inner, TYPE_CAPTION * 0.68).max(8);
    let mut lines = Vec::new();
    for detail in &dialog.detail_lines {
        lines.extend(wrap_dialog_paragraphs(detail, max_chars, 8));
    }
    lines
}

/// Center a modal in the window and place its close and action buttons.
pub fn layout(window: D2D_RECT_F, dialog: &Dialog) -> DialogLayout {
    let window_width = width(window).max(0.0);
    let window_height = height(window).max(0.0);
    let dialog_width = 440.0_f32.min((window_width - SPACE_4 * 2.0).max(0.0));
    let body_lines = dialog_body_lines(dialog, dialog_width).len().max(1) as f32;
    let detail_lines = dialog_detail_lines(dialog, dialog_width);
    let detail_height = detail_lines.len() as f32 * 18.0;
    let detail_gap = if detail_lines.is_empty() {
        0.0
    } else {
        SPACE_1
    };
    let button_height = if dialog.has_confirm() || dialog.has_cancel() {
        52.0
    } else {
        0.0
    };
    let desired_height = SPACE_5 * 2.0
        + 30.0
        + body_lines * 18.0
        + detail_gap
        + detail_height
        + button_height
        + SPACE_2;
    let dialog_height = desired_height.min((window_height - SPACE_4 * 2.0).max(0.0));
    let left = window.left + (window_width - dialog_width) / 2.0;
    let top = window.top + (window_height - dialog_height) / 2.0;
    let bounds = rect(left, top, left + dialog_width, top + dialog_height);

    let close_size = 28.0_f32.min(width(bounds)).min(height(bounds));
    let close_button = if close_size > 0.0 {
        rect(
            bounds.right - SPACE_3 - close_size,
            bounds.top + SPACE_3,
            bounds.right - SPACE_3,
            bounds.top + SPACE_3 + close_size,
        )
    } else {
        rect(0.0, 0.0, 0.0, 0.0)
    };

    let button_top = (bounds.bottom - SPACE_5 - 34.0).max(bounds.top);
    let confirm = if dialog.has_confirm() {
        let button_width = 112.0_f32.min((width(bounds) - SPACE_4 * 2.0).max(0.0));
        let right = bounds.right - SPACE_5;
        let left = (right - button_width).max(bounds.left);
        rect(left, button_top, left + button_width, button_top + 34.0)
    } else {
        rect(0.0, 0.0, 0.0, 0.0)
    };
    let cancel = if dialog.has_cancel() {
        let button_width = 112.0_f32.min((width(bounds) - SPACE_4 * 2.0).max(0.0));
        let right = if dialog.has_confirm() {
            confirm.left - SPACE_2
        } else {
            bounds.right - SPACE_5
        };
        let left = (right - button_width).max(bounds.left);
        rect(left, button_top, left + button_width, button_top + 34.0)
    } else {
        rect(0.0, 0.0, 0.0, 0.0)
    };

    DialogLayout {
        bounds,
        close_button,
        confirm_button: confirm,
        cancel_button: cancel,
    }
}

/// Paints the modal over the window. Callers paint it after the shell and page.
pub fn paint(
    canvas: &Canvas,
    window: D2D_RECT_F,
    measured: &DialogLayout,
    dialog: &Dialog,
    focused: Option<FocusId>,
    hovered: Option<DialogHit>,
    motion: Option<(&MotionState, u64)>,
) -> Result<()> {
    if width(window) <= 0.0 || height(window) <= 0.0 {
        return Ok(());
    }
    canvas.fill_rect(window, brush_ref(&canvas.brushes.veil));
    let bounds = measured.bounds;
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return Ok(());
    }
    canvas.fill_round(bounds, RADIUS_DIALOG, brush_ref(&canvas.brushes.card));
    canvas.stroke_round(
        bounds,
        RADIUS_DIALOG,
        brush_ref(&canvas.brushes.border),
        1.0,
    );

    let close = measured.close_button;
    if width(close) > 0.0 && height(close) > 0.0 {
        let close_target = if hovered == Some(DialogHit::Close) {
            1.0
        } else {
            0.0
        };
        let close_weight = motion.map_or(close_target, |(motion, now_ms)| {
            motion.control_fade_str(
                "dialog-close-hover",
                close_target,
                now_ms,
                motion::DURATION_FAST,
                Easing::Decelerate,
            )
        });
        if close_weight > 0.001 {
            let _ = crate::host::paint_with_alpha(canvas.target, close, close_weight, || {
                canvas.fill_round(close, RADIUS_CONTROL, brush_ref(&canvas.brushes.card_hover));
                Ok(())
            });
        }
        if focused == Some(DIALOG_CLOSE_ID) {
            canvas.focus_ring(close, RADIUS_CONTROL);
        }
        let inset_close = inset(close, SPACE_2, SPACE_2);
        let icon = brush_ref(&canvas.brushes.muted);
        canvas.line(
            inset_close.left,
            inset_close.top,
            inset_close.right,
            inset_close.bottom,
            1.6,
            icon,
        );
        canvas.line(
            inset_close.right,
            inset_close.top,
            inset_close.left,
            inset_close.bottom,
            1.6,
            icon,
        );
    }

    let inner = inset(bounds, SPACE_5, SPACE_5);
    let title_right = if width(close) > 0.0 {
        (close.left - SPACE_2).max(inner.left)
    } else {
        inner.right
    };
    let title_bounds = rect(
        inner.left,
        inner.top,
        title_right,
        (inner.top + 28.0).min(inner.bottom),
    );
    canvas.text_heading(&dialog.title, title_bounds, brush_ref(&canvas.brushes.ink));

    let buttons_top = if dialog.has_confirm() {
        measured.confirm_button.top
    } else if dialog.has_cancel() {
        measured.cancel_button.top
    } else {
        bounds.bottom - SPACE_4
    };
    let body_top = title_bounds.bottom + SPACE_2;
    let body_bottom = (buttons_top - SPACE_3).max(body_top);
    let body_lines = dialog_body_lines(dialog, width(bounds));
    let detail_lines = dialog_detail_lines(dialog, width(bounds));
    let detail_height = detail_lines.len() as f32 * 18.0;
    let detail_gap = if detail_lines.is_empty() {
        0.0
    } else {
        SPACE_1
    };
    let body_available = (body_bottom - body_top - detail_height - detail_gap).max(0.0);
    let body_capacity = (body_available / 18.0).floor() as usize;
    let mut line_top = body_top;
    let shown_body = body_lines.len().min(body_capacity.max(1));
    for (index, line) in body_lines.iter().take(shown_body).enumerate() {
        if line_top + 18.0 > body_bottom + 0.5 {
            break;
        }
        let more = index + 1 == shown_body && body_lines.len() > shown_body;
        let text = if more {
            format!("{} ...", line.trim_end())
        } else {
            line.clone()
        };
        canvas.text_small(
            &charts::fit_text(&text, width(inner), TYPE_SMALL),
            rect(inner.left, line_top, inner.right, line_top + 18.0),
            brush_ref(&canvas.brushes.muted),
        );
        line_top += 18.0;
    }
    if !detail_lines.is_empty() {
        line_top += detail_gap;
        let detail_top = line_top;
        let shown_details = detail_lines
            .iter()
            .enumerate()
            .take_while(|(index, _)| detail_top + 18.0 + *index as f32 * 18.0 <= body_bottom + 0.5)
            .count();
        if shown_details > 0 {
            let panel = rect(
                (inner.left - SPACE_2).max(bounds.left + SPACE_2),
                (detail_top - 6.0).max(body_top).min(body_bottom),
                (inner.right + SPACE_2).min(bounds.right - SPACE_2),
                (detail_top + shown_details as f32 * 18.0 + 6.0)
                    .min(body_bottom)
                    .max(body_top),
            );
            canvas.nested_row(panel, false, false);
        }
    }
    for (index, line) in detail_lines.iter().enumerate() {
        if line_top + 18.0 > body_bottom + 0.5 {
            break;
        }
        let no_room_for_next = line_top + 36.0 > body_bottom + 0.5;
        let more = no_room_for_next && index + 1 < detail_lines.len();
        let text = if more {
            format!("{} ...", line.trim_end())
        } else {
            line.clone()
        };
        canvas.text_caption(
            &charts::fit_text(&text, width(inner), TYPE_CAPTION),
            rect(inner.left, line_top, inner.right, line_top + 18.0),
            brush_ref(&canvas.brushes.muted),
        );
        line_top += 18.0;
    }

    if let (true, Some(label)) = (dialog.has_confirm(), dialog.confirm_label.as_deref()) {
        let bounds = measured.confirm_button;
        let kind = if dialog.destructive {
            ButtonKind::Danger
        } else {
            ButtonKind::Primary
        };
        let icon = if dialog.destructive {
            Icon::Alert
        } else {
            Icon::Check
        };
        let focused_now = focused == Some(DIALOG_CONFIRM_ID);
        let target = if focused_now || hovered == Some(DialogHit::Confirm) {
            1.0
        } else {
            0.0
        };
        let weight = motion.map_or(target, |(motion, now_ms)| {
            motion.control_fade_str(
                "dialog-confirm-hover",
                target,
                now_ms,
                motion::DURATION_FAST,
                Easing::Decelerate,
            )
        });
        let hover_visual = if focused_now {
            ButtonVisual::Focused
        } else {
            ButtonVisual::Hover
        };
        canvas.button_feedback_icon(
            bounds,
            icon,
            label,
            kind,
            hover_visual,
            weight,
            0.0,
            focused_now,
        );
    }
    if let (true, Some(label)) = (dialog.has_cancel(), dialog.cancel_label.as_deref()) {
        let bounds = measured.cancel_button;
        let focused_now = focused == Some(DIALOG_CANCEL_ID);
        let target = if focused_now || hovered == Some(DialogHit::Cancel) {
            1.0
        } else {
            0.0
        };
        let weight = motion.map_or(target, |(motion, now_ms)| {
            motion.control_fade_str(
                "dialog-cancel-hover",
                target,
                now_ms,
                motion::DURATION_FAST,
                Easing::Decelerate,
            )
        });
        let hover_visual = if focused_now {
            ButtonVisual::Focused
        } else {
            ButtonVisual::Hover
        };
        canvas.button_feedback_icon(
            bounds,
            Icon::Cross,
            label,
            ButtonKind::Secondary,
            hover_visual,
            weight,
            0.0,
            focused_now,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_wrapping_preserves_paragraph_breaks_and_reserves_lines() {
        let dialog = Dialog::alert(
            "Alerts",
            "First alert message is long enough to wrap at the modal width.\nSecond alert message stays separate.",
        );
        let lines = dialog_body_lines(&dialog, 440.0);
        let first = lines
            .iter()
            .position(|line| line.contains("First alert"))
            .expect("first paragraph line");
        let second = lines
            .iter()
            .position(|line| line.contains("Second alert"))
            .expect("second paragraph line");
        assert!(first < second);
        let detail = Dialog::confirmation("Stop process?", "Body", "Stop", true);
        let mut detail = detail;
        detail.detail_lines.push(
            "C:\\A\\VERY\\LONG\\PATH\\THAT\\SHOULD\\WRAP\\WITHOUT\\CLIPPING\\tool.exe".to_string(),
        );
        let wrapped_details = dialog_detail_lines(&detail, 440.0);
        assert!(wrapped_details.len() > 1);
        assert!(wrapped_details.iter().all(|line| !line.is_empty()));
    }

    #[test]
    fn constructors_set_kind_buttons_and_destructive_flag() {
        let confirm =
            Dialog::confirmation("Clean now?", "Runs the selected operations.", "Clean", true);
        assert_eq!(confirm.kind, DialogKind::Confirmation);
        assert_eq!(confirm.confirm_label.as_deref(), Some("Clean"));
        assert_eq!(confirm.cancel_label.as_deref(), Some("Cancel"));
        assert!(confirm.destructive);
        assert!(confirm.has_confirm() && confirm.has_cancel());

        let receipt = Dialog::receipt("Finished", "Done", ["one".to_string()]);
        assert_eq!(receipt.kind, DialogKind::Receipt);
        assert!(receipt.has_confirm() && !receipt.has_cancel());

        let export = Dialog::export("Export", "Choose a file", Vec::<String>::new());
        assert_eq!(export.kind, DialogKind::Export);
        assert!(export.has_cancel());

        let alert = Dialog::alert("Heads up", "Something happened");
        assert_eq!(alert.kind, DialogKind::Alert);
        assert!(alert.has_confirm() && !alert.has_cancel());
    }

    #[test]
    fn destructive_dialogs_cancel_on_outside_x_and_escape() {
        let destructive = Dialog::confirmation("Clean now?", "Body", "Clean", true);
        for reason in [
            DialogCloseReason::Outside,
            DialogCloseReason::CloseButton,
            DialogCloseReason::Escape,
        ] {
            assert_eq!(close_choice(&destructive, reason), DialogChoice::Cancel);
        }
        let ordinary = Dialog::alert("Notice", "Body");
        for reason in [
            DialogCloseReason::Outside,
            DialogCloseReason::CloseButton,
            DialogCloseReason::Escape,
        ] {
            assert_eq!(close_choice(&ordinary, reason), DialogChoice::Dismiss);
        }
    }

    #[test]
    fn dialog_focus_traps_and_restores_the_previous_control() {
        let mut focus = FocusState::new();
        focus.set_order([FocusId::new("sidebar-brand"), FocusId::new("nav-overview")]);
        focus.focus(FocusId::new("nav-overview"));
        let dialog = Dialog::confirmation("Clean now?", "Body", "Clean", true);
        assert!(open_focus(&mut focus, &dialog));
        assert_eq!(focus.active(), Some(DIALOG_CONFIRM_ID));
        assert_eq!(focus.overlay_kind(), Some(OverlayKind::Dialog));
        assert_eq!(focus.focus_next(), Some(DIALOG_CANCEL_ID));
        assert_eq!(focus.focus_next(), Some(DIALOG_CLOSE_ID));
        assert_eq!(focus.focus_next(), Some(DIALOG_CONFIRM_ID));
        assert_eq!(focus.active(), Some(DIALOG_CONFIRM_ID));
        assert_eq!(close_focus(&mut focus), Some(FocusId::new("nav-overview")));
        assert!(!focus.captures_input());
        assert_eq!(focus.active(), Some(FocusId::new("nav-overview")));
    }

    #[test]
    fn restore_focus_keeps_restored_control_after_rebuilding_order() {
        let mut focus = FocusState::new();
        focus.set_order([FocusId::new("sidebar-brand"), FocusId::new("nav-overview")]);
        focus.focus(FocusId::new("nav-overview"));
        let dialog = Dialog::confirmation("Clean now?", "Body", "Clean", true);
        assert!(open_focus(&mut focus, &dialog));
        focus.focus(DIALOG_CANCEL_ID);
        let restored = restore_focus(
            &mut focus,
            [FocusId::new("sidebar-brand"), FocusId::new("nav-overview")],
        );
        assert_eq!(restored, Some(FocusId::new("nav-overview")));
        assert_eq!(focus.active(), Some(FocusId::new("nav-overview")));
        assert!(!focus.captures_input());
    }

    #[test]
    fn restore_focus_falls_back_when_the_saved_control_is_gone() {
        let mut focus = FocusState::new();
        focus.set_order([FocusId::new("sidebar-brand"), FocusId::new("nav-overview")]);
        focus.focus(FocusId::new("nav-overview"));
        let dialog = Dialog::alert("Notice", "Body");
        assert!(open_focus(&mut focus, &dialog));
        let restored = restore_focus(&mut focus, [FocusId::new("sidebar-brand")]);
        assert_eq!(restored, Some(FocusId::new("sidebar-brand")));
        assert_eq!(focus.active(), Some(FocusId::new("sidebar-brand")));
    }

    #[test]
    fn dialog_layout_hits_buttons_inside_and_outside() {
        let window = rect(0.0, 0.0, 760.0, 620.0);
        let dialog =
            Dialog::confirmation("Clean now?", "Runs the selected operations.", "Clean", true);
        let measured = layout(window, &dialog);
        assert!(contains(window, measured.bounds.left, measured.bounds.top));
        assert_eq!(
            measured.hit(
                measured.confirm_button.left + 4.0,
                measured.confirm_button.top + 4.0
            ),
            DialogHit::Confirm
        );
        assert_eq!(
            measured.hit(
                measured.cancel_button.left + 4.0,
                measured.cancel_button.top + 4.0
            ),
            DialogHit::Cancel
        );
        assert_eq!(
            measured.hit(
                measured.close_button.left + 4.0,
                measured.close_button.top + 4.0
            ),
            DialogHit::Close
        );
        assert_eq!(
            measured.hit(measured.bounds.left + 2.0, measured.bounds.top + 40.0),
            DialogHit::Inside
        );
        assert_eq!(measured.hit(2.0, 2.0), DialogHit::Outside);
    }

    #[test]
    fn focus_order_omits_missing_buttons_and_keeps_close() {
        let receipt = Dialog::receipt("Done", "Body", Vec::<String>::new());
        assert_eq!(
            focus_order(&receipt),
            vec![DIALOG_CONFIRM_ID, DIALOG_CLOSE_ID]
        );
        let confirmation = Dialog::confirmation("Sure?", "Body", "Go", false);
        assert_eq!(
            focus_order(&confirmation),
            vec![DIALOG_CONFIRM_ID, DIALOG_CANCEL_ID, DIALOG_CLOSE_ID]
        );
    }
}
