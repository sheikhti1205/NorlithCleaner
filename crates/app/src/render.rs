//! Renders one page into a DIB and writes it as a PNG for the self-check.

use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::File;
use std::io::BufWriter;

use norlith_core::rail::{RailLayout, RectF};
use norlith_core::settings::AppTheme;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC, HGDIOBJ,
    ROP_CODE, SRCCOPY,
};

use crate::history_store::HistoryStore;
use crate::rail_paint::{self, Scene};
use crate::sampler::telemetry::TelemetryBundle;
use crate::state::Shell;
use crate::ui::dialogs::Dialog;
use crate::ui::focus::FocusId;
use crate::ui::motion;
use crate::ui::motion::MotionState;
use crate::ui::pages::{self, PageContext, PageViewState};
use crate::ui::search::SearchIndex;
use crate::ui::widgets::Canvas;
use crate::ui::{self, ScrollContainer, ShellFrame};

pub(crate) struct Dib {
    memory: HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    previous: HGDIOBJ,
    bits: *mut c_void,
    width: i32,
    height: i32,
    len: usize,
}

impl Dib {
    pub(crate) fn new(width: i32, height: i32) -> Result<Dib, String> {
        if width <= 0 || height <= 0 {
            return Err(format!(
                "The picture bitmap size ({width}x{height}) must be positive"
            ));
        }
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|len| *len <= isize::MAX as usize)
            .ok_or_else(|| format!("The picture bitmap size ({width}x{height}) is too large"))?;
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));

            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;

            let mut bits: *mut c_void = std::ptr::null_mut();
            let created = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            ReleaseDC(None, screen);

            let bitmap = match created {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(memory);
                    return Err(format!("The picture bitmap could not be created: {error}"));
                }
            };
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(memory);
                return Err("The picture bitmap has no pixel memory".to_string());
            }
            let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
            Ok(Dib {
                memory,
                bitmap,
                previous,
                bits,
                width,
                height,
                len,
            })
        }
    }

    /// Copies a physical screen rectangle into this DIB. CAPTUREBLT includes
    /// layered and DirectComposition windows.
    pub(crate) fn copy_from_screen(&mut self, left: i32, top: i32) -> Result<(), String> {
        unsafe {
            let screen = GetDC(None);
            let copied = BitBlt(
                self.memory,
                0,
                0,
                self.width,
                self.height,
                Some(screen),
                left,
                top,
                ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
            );
            ReleaseDC(None, screen);
            copied.map_err(|error| format!("The screen could not be copied: {error}"))
        }
    }

    /// Top-down 32bpp DIB pixels: B, G, R, unused bytes per pixel.
    pub(crate) fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits as *const u8, self.len) }
    }

    fn rgba(&self) -> Vec<u8> {
        let pixels = self.pixels();
        let mut out = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            out.push(pixel[2]);
            out.push(pixel[1]);
            out.push(pixel[0]);
            out.push(255);
        }
        out
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory);
        }
    }
}

fn properties() -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    }
}

/// Draws one page into a top-down DIB, writes it as a PNG, and reports its
/// distinct-colour count and file size.
pub fn capture_page(
    shell: &Shell,
    path: &std::path::Path,
    width: u32,
    height: u32,
) -> Result<(u32, u64), String> {
    capture_page_with_theme(shell, path, width, height, None)
}

/// Capture-only state overrides for the self-check page images.
#[derive(Default)]
pub struct CaptureOptions {
    /// Overrides the shell's theme for this capture only.
    pub theme: Option<AppTheme>,
    /// Starting theme for a pinned theme-blend capture.
    pub theme_from: Option<AppTheme>,
    /// Replaces the sampled telemetry bundle for this capture.
    pub telemetry: Option<TelemetryBundle>,
    /// Content scroll offset; `None` keeps the shell's stored offset.
    pub scroll_offset: Option<f32>,
    /// Paints a modal dialog over the page.
    pub dialog: Option<Dialog>,
    /// Focus ring shown inside the painted dialog.
    pub focused: Option<FocusId>,
    /// Replaces the page view state.
    pub view: Option<PageViewState>,
    /// Replaces the in-memory history store for this capture only.
    pub history: Option<HistoryStore>,
    /// Frozen motion state for pinned-time frames; `None` renders settled.
    pub motion: Option<MotionState>,
    /// Paint time in milliseconds paired with `motion`.
    pub now_ms: u64,
}

/// Draws one dashboard page through the shared shell paint path. `theme`
/// overrides the shell's theme for this capture only and writes no settings.
pub fn capture_page_with_theme(
    shell: &Shell,
    path: &std::path::Path,
    width: u32,
    height: u32,
    theme: Option<AppTheme>,
) -> Result<(u32, u64), String> {
    let options = CaptureOptions {
        theme,
        ..CaptureOptions::default()
    };
    capture_page_with_options(shell, path, width, height, options)
}

/// One fully rendered dashboard frame with its measured layout.
struct RenderedPage {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    layout: ui::ShellLayout,
    viewport: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F,
    content_height: f32,
    ui_scale: f32,
}

/// Draws one dashboard page with capture-only state overrides and returns
/// its raw RGBA pixels, layout and scroll measurements.
fn render_page_rgba(
    shell: &Shell,
    width: u32,
    height: u32,
    options: CaptureOptions,
) -> Result<RenderedPage, String> {
    let CaptureOptions {
        theme,
        theme_from,
        telemetry,
        scroll_offset,
        dialog,
        focused,
        view,
        history: history_override,
        motion: motion_override,
        now_ms: override_now_ms,
    } = options;
    let width_f = width as f32;
    let height_f = height as f32;
    let width_i = width as i32;
    let height_i = height as i32;
    let capture_settings = shell.current_settings();
    let ui_scale = capture_settings.app_ui_scale().max(0.01);
    let logical_width = width_f / ui_scale;
    let logical_height = height_f / ui_scale;
    let dib = Dib::new(width_i, height_i)?;

    let page = shell.current_page();
    let query = shell.search_query();
    let search_open = shell.search_open();
    let search_index = SearchIndex::build(shell.diagnostic, shell.import_preview.is_some());
    let telemetry = telemetry.unwrap_or_else(|| {
        crate::sampler::telemetry::TelemetryCollector::new()
            .collect(&mut crate::sampler::Sampler::new())
    });
    let sidebar_pages = ui::SidebarPages::from_discrete_name(telemetry.discrete_gpu.primary_name());
    let search_results = if search_open {
        search_index.filter_for(&query, &sidebar_pages)
    } else {
        Vec::new()
    };
    let history = history_override.unwrap_or_else(HistoryStore::new_in_memory);
    let view = view.unwrap_or_default();
    let (motion, now_ms) = match motion_override {
        Some(motion) => (motion, override_now_ms),
        None => {
            let mut motion = MotionState::new(true);
            motion.snap_all(0);
            (motion, 0)
        }
    };
    let system_light = crate::theme::system_is_light();
    let target_tokens = match theme {
        Some(theme) => crate::ui::tokens::for_theme(theme, system_light),
        None => crate::ui::tokens::for_settings(&shell.current_settings(), system_light),
    };
    let theme_progress =
        crate::host::clamp_alpha(motion.sample(motion::THEME, now_ms).unwrap_or(1.0));
    let tokens = match theme_from {
        Some(from) if theme_progress < 0.999 => crate::ui::tokens::blend(
            crate::ui::tokens::for_theme(from, system_light),
            target_tokens,
            theme_progress,
        ),
        _ => target_tokens,
    };
    let collapsed = shell.sidebar_collapsed();
    let expansion = motion
        .sample(motion::SIDEBAR, now_ms)
        .unwrap_or(if collapsed { 0.0 } else { 1.0 });
    let layout =
        ui::shell_layout_with_expansion(logical_width, logical_height, collapsed, expansion);
    let viewport = ui::content_viewport(&layout);
    let viewport_width = (viewport.right - viewport.left).max(0.0);
    let viewport_height = (viewport.bottom - viewport.top).max(0.0);
    let override_scroll = scroll_offset.is_some();
    let stored_offset = scroll_offset.unwrap_or_else(|| shell.scroll_offset(page));
    let measure_context = PageContext {
        page,
        shell,
        telemetry: &telemetry,
        previous_telemetry: None,
        value_tween: 1.0,
        history: &history,
        tokens: &tokens,
        layout: &layout,
        viewport,
        viewport_width,
        viewport_height,
        content_width: pages::page_content_width(viewport),
        scroll_offset: stored_offset,
        motion: &motion,
        now_ms,
        hover: None,
        mouse: None,
        pressed_action: None,
        focused: None,
        view: &view,
    };
    let mut scroll = ScrollContainer::new(viewport_height);
    scroll.set_content_height(pages::content_height(&measure_context));
    scroll.set_offset(stored_offset);
    if scroll.offset != stored_offset && !override_scroll {
        shell.set_scroll_offset(page, scroll.offset);
    }
    let mut frame = ShellFrame::for_page(page, scroll, &sidebar_pages);
    frame.search_open = search_open;
    frame.search_query = query.as_str();
    frame.search_results = search_results.as_slice();
    frame.search_selection = shell.search_selection();
    frame.search_field_focused = search_open;

    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
            .map_err(|error| format!("The drawing factory could not be created: {error}"))?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .map_err(|error| format!("The text factory could not be created: {error}"))?;
        let target: ID2D1DCRenderTarget = factory
            .CreateDCRenderTarget(&properties())
            .map_err(|error| format!("The picture target could not be created: {error}"))?;
        let bounds = RECT {
            left: 0,
            top: 0,
            right: width_i,
            bottom: height_i,
        };
        target
            .BindDC(dib.memory, &bounds)
            .map_err(|error| format!("The picture target could not bind the bitmap: {error}"))?;

        let previous_text_scale = crate::ui::charts::text_scale_percent();
        crate::ui::charts::set_text_scale_percent(capture_settings.app_text_scale_percent);
        target.BeginDraw();
        let base: &ID2D1RenderTarget = &target;
        let motion_frame = motion.sample_frame(now_ms);
        let alphas = crate::host::motion_alphas_from_frame(&motion_frame);
        let window_alpha = crate::host::clamp_alpha(motion_frame.window);
        let page_alpha = crate::host::clamp_alpha(motion_frame.page);
        let window_offset = (1.0 - window_alpha) * motion::WINDOW_RISE_DIP;
        let page_slide = (1.0 - page_alpha) * motion::PAGE_RISE_DIP;
        let matrix = windows::Foundation::Numerics::Matrix3x2 {
            m11: ui_scale,
            m12: 0.0,
            m21: 0.0,
            m22: ui_scale,
            m31: 0.0,
            m32: window_offset * ui_scale,
        };
        base.SetTransform(&matrix);
        let context = PageContext {
            page,
            shell,
            telemetry: &telemetry,
            previous_telemetry: None,
            value_tween: 1.0,
            history: &history,
            tokens: &tokens,
            layout: &layout,
            viewport,
            viewport_width,
            viewport_height,
            content_width: pages::page_content_width(viewport),
            scroll_offset: frame.scroll.offset - page_slide,
            motion: &motion,
            now_ms,
            hover: None,
            mouse: None,
            pressed_action: None,
            focused: None,
            view: &view,
        };
        let bounds = ui::window_bounds(&layout);
        let draw_result: windows::core::Result<()> = (|| {
            let canvas = Canvas::new(base, &write, &tokens, shell.current_settings().icon_pack)?;
            crate::host::paint_with_alpha(base, bounds, window_alpha, || {
                ui::paint_shell(&canvas, &layout, &frame)?;
                crate::host::paint_with_alpha(base, bounds, alphas.page, || {
                    let _page_output = pages::draw(&canvas, &layout, &context);
                    ui::paint_scrollbar(&canvas, &layout, &frame);
                    if let Some(menu) = context.shell.chart_menu() {
                        pages::paint_chart_menu(&canvas, &context, &menu);
                    }
                    Ok(())
                })?;
                if let Some(draft) = shell.schedule_draft() {
                    pages::schedule::paint_popup(&canvas, &context, bounds, &draft);
                }
                if let Some(draft) = shell.combo_customize() {
                    pages::paint_combo_popup(&canvas, &context, bounds, &draft, None);
                }
                if search_open {
                    crate::host::paint_with_alpha(base, bounds, alphas.search, || {
                        ui::paint_search_overlay(&canvas, &layout, &frame, alphas.search)
                    })?;
                }
                if let Some(dialog) = dialog.as_ref() {
                    crate::host::paint_with_alpha(base, bounds, alphas.dialog, || {
                        ui::paint_dialog_overlay(
                            &canvas,
                            &layout,
                            dialog,
                            focused,
                            None,
                            Some((&motion, now_ms)),
                        )
                    })?;
                }
                Ok(())
            })
        })();
        base.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
        let end_result = target.EndDraw(None, None);
        crate::ui::charts::set_text_scale_percent(previous_text_scale);
        if let Err(error) = draw_result {
            return Err(format!("The shell could not be painted: {error}"));
        }
        end_result.map_err(|error| format!("The page could not be drawn: {error}"))?;
    }

    Ok(RenderedPage {
        rgba: dib.rgba(),
        width,
        height,
        layout,
        viewport,
        content_height: scroll.content_height,
        ui_scale,
    })
}

/// Distinct sample colour count and PNG bytes for one rendered image.
fn png_summary_and_write(
    rgba: &[u8],
    width: u32,
    height: u32,
    path: &std::path::Path,
) -> Result<(u32, u64), String> {
    let mut seen: HashSet<u32> = HashSet::new();
    let total = rgba.len() / 4;
    let step = (total / 4096).max(1);
    let mut index = 0usize;
    while index < total && seen.len() < 512 {
        let offset = index * 4;
        let packed = u32::from_le_bytes([
            rgba[offset],
            rgba[offset + 1],
            rgba[offset + 2],
            rgba[offset + 3],
        ]);
        seen.insert(packed);
        index += step;
    }

    let file =
        File::create(path).map_err(|error| format!("The picture could not be written: {error}"))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("The picture could not be encoded: {error}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|error| format!("The picture could not be encoded: {error}"))?;
    drop(writer);

    let bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    Ok((seen.len() as u32, bytes))
}

/// Draws one dashboard page with capture-only state overrides. Nothing is
/// written to the shell's settings or activity files.
pub fn capture_page_with_options(
    shell: &Shell,
    path: &std::path::Path,
    width: u32,
    height: u32,
    options: CaptureOptions,
) -> Result<(u32, u64), String> {
    let rendered = render_page_rgba(shell, width, height, options)?;
    png_summary_and_write(&rendered.rgba, rendered.width, rendered.height, path)
}

fn scroll_options_at(base: &CaptureOptions, scroll: f32) -> CaptureOptions {
    CaptureOptions {
        theme: base.theme,
        theme_from: base.theme_from,
        telemetry: base.telemetry.clone(),
        scroll_offset: Some(scroll),
        dialog: base.dialog.clone(),
        focused: base.focused,
        view: base.view.clone(),
        history: base.history.clone(),
        motion: None,
        now_ms: 0,
    }
}

/// Captures a whole scrolling page at one fixed viewport size and stitches
/// overlapping native strips into a single content-height PNG. The sidebar,
/// topbar and scrollbar gutter are excluded; content layout must remain
/// identical across strips and overlap pixels must match.
pub fn capture_full_scroll_page(
    shell: &Shell,
    path: &std::path::Path,
    width: u32,
    height: u32,
    base: &CaptureOptions,
) -> Result<(u32, u64), String> {
    let first = render_page_rgba(shell, width, height, scroll_options_at(base, 0.0))?;
    let ui_scale = first.ui_scale;
    let viewport = first.viewport;
    let content_height = first.content_height;
    let viewport_height = (viewport.bottom - viewport.top).max(0.0);
    let content_width = pages::page_content_width(viewport);
    let x0 = ((viewport.left * ui_scale).floor() as i32).clamp(0, width as i32 - 1);
    let x1 =
        (((viewport.left + content_width) * ui_scale).ceil() as i32).clamp(x0 + 1, width as i32);
    let crop_width = (x1 - x0) as usize;
    let viewport_top_px = viewport.top * ui_scale;
    let content_px = (content_height * ui_scale).ceil().max(1.0) as usize;
    let mut stitched = vec![0u8; crop_width * content_px * 4];
    let mut filled_rows = 0usize;
    let overlap_dip = 8.0_f32;
    // Pages with fixed chrome (Settings heading/alert/picker) keep that band
    // drawn at the same screen rows in every strip. Stitch only the scrolling
    // body below it and advance by the body's visible height.
    let pinned_top_px = if shell.current_page() == crate::state::Page::Settings {
        let layout = pages::settings::layout_for_state_selected(
            content_width,
            shell.custom_protected_process_names().len(),
            !shell.alert_status().active.is_empty(),
            shell.settings_section(),
        );
        layout.body_top * ui_scale
    } else {
        0.0
    };
    let pinned_top_dip = pinned_top_px / ui_scale;
    let step_dip = if pinned_top_px > 0.0 {
        ((viewport_height - pinned_top_dip).max(16.0) - overlap_dip).max(16.0)
    } else {
        (viewport_height - overlap_dip).max(16.0)
    };
    let max_scroll = (content_height - viewport_height).max(0.0);
    let mut scroll = 0.0_f32;
    let mut strips = 0usize;
    loop {
        let rendered = if strips == 0 {
            first_rgba_from(first.rgba.clone(), &first, width, height)
        } else {
            render_page_rgba(shell, width, height, scroll_options_at(base, scroll))?
        };
        if (rendered.content_height - content_height).abs() > 0.5
            || (rendered.viewport.top - viewport.top).abs() > 0.01
            || (rendered.viewport.bottom - viewport.bottom).abs() > 0.01
        {
            return Err(
                "The page layout changed while scrolling; full-page capture stopped.".to_string(),
            );
        }
        let out_start = (scroll * ui_scale).ceil() as usize;
        let out_end = (((scroll + viewport_height) * ui_scale).ceil() as usize).min(content_px);
        let mut mismatched = 0usize;
        let mut compared = 0usize;
        for out_row in out_start..out_end {
            let content_y_dip = (out_row as f32 + 0.5) / ui_scale;
            let src_y_dip = viewport_top_px / ui_scale + content_y_dip - scroll;
            if strips > 0 && pinned_top_px > 0.0 && src_y_dip < viewport.top + pinned_top_dip {
                continue;
            }
            let src_row = (src_y_dip * ui_scale).floor() as i32;
            if src_row < 0 || src_row >= rendered.height as i32 {
                continue;
            }
            let src_start = (src_row as usize * rendered.width as usize + x0 as usize) * 4;
            let dst_start = (out_row * crop_width) * 4;
            let src = &rendered.rgba[src_start..src_start + crop_width * 4];
            let dst = &mut stitched[dst_start..dst_start + crop_width * 4];
            if out_row < filled_rows {
                for (a, b) in dst.iter().zip(src.iter()) {
                    compared += 1;
                    if a != b {
                        mismatched += 1;
                    }
                }
            }
            dst.copy_from_slice(src);
        }
        if compared > 0 && mismatched * 100 > compared * 2 {
            return Err(format!(
                "Overlapping scroll strips disagreed on {} of {} bytes.",
                mismatched, compared
            ));
        }
        filled_rows = filled_rows.max(out_end);
        strips += 1;
        if out_end >= content_px || scroll >= max_scroll - 0.01 {
            break;
        }
        scroll = (scroll + step_dip).min(max_scroll);
        if strips > 256 {
            return Err("The page needed too many strips to capture.".to_string());
        }
    }
    if filled_rows < content_px {
        return Err("The stitched page did not reach its full content height.".to_string());
    }
    png_summary_and_write(&stitched, crop_width as u32, content_px as u32, path)
}

fn first_rgba_from(rgba: Vec<u8>, first: &RenderedPage, width: u32, height: u32) -> RenderedPage {
    RenderedPage {
        rgba,
        width,
        height,
        layout: first.layout,
        viewport: first.viewport,
        content_height: first.content_height,
        ui_scale: first.ui_scale,
    }
}

/// Draws the rail scene into a DIB and writes it as a PNG for the CI artifact.
///
/// The capture uses the full work-area canvas, so `layout.window` is widened to
/// the bitmap while the rail coordinates stay exactly as the layout computed
/// them.
pub fn capture_rail(
    layout_in: &RailLayout,
    scene: &Scene,
    path: &std::path::Path,
    width: u32,
    height: u32,
) -> Result<(u32, u64), String> {
    let width_i = width as i32;
    let height_i = height as i32;
    let dib = Dib::new(width_i, height_i)?;
    let mut layout = *layout_in;
    layout.window = RectF::new(0.0, 0.0, width as f32, height as f32);

    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
            .map_err(|error| format!("The drawing factory could not be created: {error}"))?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .map_err(|error| format!("The text factory could not be created: {error}"))?;
        let target: ID2D1DCRenderTarget = factory
            .CreateDCRenderTarget(&properties())
            .map_err(|error| format!("The rail target could not be created: {error}"))?;
        let bounds = RECT {
            left: 0,
            top: 0,
            right: width_i,
            bottom: height_i,
        };
        target
            .BindDC(dib.memory, &bounds)
            .map_err(|error| format!("The rail target could not bind the bitmap: {error}"))?;
        target.BeginDraw();
        let background = D2D1_COLOR_F {
            r: 0x2a as f32 / 255.0,
            g: 0x2e as f32 / 255.0,
            b: 0x36 as f32 / 255.0,
            a: 1.0,
        };
        target.Clear(Some(&background));
        let base: &ID2D1RenderTarget = &target;
        rail_paint::draw_scene(base, &factory, &write, &layout, scene)
            .map_err(|error| format!("The rail could not be drawn: {error}"))?;
        target
            .EndDraw(None, None)
            .map_err(|error| format!("The rail picture could not be finished: {error}"))?;
    }

    let rgba = dib.rgba();
    let mut seen: HashSet<u32> = HashSet::new();
    let total = rgba.len() / 4;
    let step = (total / 4096).max(1);
    let mut index = 0usize;
    while index < total && seen.len() < 512 {
        let offset = index * 4;
        let packed = u32::from_le_bytes([
            rgba[offset],
            rgba[offset + 1],
            rgba[offset + 2],
            rgba[offset + 3],
        ]);
        seen.insert(packed);
        index += step;
    }

    let file = File::create(path)
        .map_err(|error| format!("The rail picture could not be written: {error}"))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("The rail picture could not be encoded: {error}"))?;
    writer
        .write_image_data(&rgba)
        .map_err(|error| format!("The rail picture could not be encoded: {error}"))?;
    drop(writer);

    let bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    Ok((seen.len() as u32, bytes))
}

/// Photographs the composed desktop over `area` (physical screen pixels) into
/// a PNG. CAPTUREBLT includes layered and DirectComposition windows, so this
/// shows what the rail window actually presents, not just what it drew.
pub fn capture_screen(area: RectF, path: &std::path::Path) -> Result<(u32, u64), String> {
    let width = area.width.max(1.0) as i32;
    let height = area.height.max(1.0) as i32;
    let mut dib = Dib::new(width, height)?;

    dib.copy_from_screen(area.left as i32, area.top as i32)?;

    let rgba = dib.rgba();
    let mut seen: HashSet<u32> = HashSet::new();
    let total = rgba.len() / 4;
    let step = (total / 4096).max(1);
    let mut index = 0usize;
    while index < total && seen.len() < 512 {
        let offset = index * 4;
        let packed = u32::from_le_bytes([
            rgba[offset],
            rgba[offset + 1],
            rgba[offset + 2],
            rgba[offset + 3],
        ]);
        seen.insert(packed);
        index += step;
    }

    let file = File::create(path)
        .map_err(|error| format!("The screen picture could not be written: {error}"))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("The screen picture could not be encoded: {error}"))?;
    writer
        .write_image_data(&rgba)
        .map_err(|error| format!("The screen picture could not be encoded: {error}"))?;
    drop(writer);

    let bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    Ok((seen.len() as u32, bytes))
}
