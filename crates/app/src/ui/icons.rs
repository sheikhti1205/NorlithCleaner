//! Vector icons drawn with the shared `Canvas` primitives so the shell uses
//! consistent line icons instead of text abbreviations or glyph fonts.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1Brush;

use norlith_core::settings::IconPack;

use crate::state::Page;
use crate::ui::icon_data::{self, IconPath};
use crate::ui::widgets::{height, rect, width, Canvas};

/// One named interface icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Overview,
    Cpu,
    Memory,
    Gpu,
    Npu,
    Storage,
    Battery,
    Cleanup,
    Activity,
    Settings,
    Search,
    Plus,
    Minus,
    Check,
    Cross,
    Alert,
    Bell,
    Clock,
    Play,
    Download,
    Upload,
    Copy,
    Trash,
    Calendar,
    Palette,
    Rail,
    Shield,
    Info,
    Music,
    Save,
    Sliders,
    ChevronLeft,
    ChevronRight,
    ArrowUp,
    ArrowDown,
    Brand,
    Stop,
    Restart,
    RestartExplorer,
}

impl Icon {
    /// Every icon in the order of the generated Lucide and Tabler tables.
    pub const ALL: [Icon; 39] = [
        Icon::Overview,
        Icon::Cpu,
        Icon::Memory,
        Icon::Gpu,
        Icon::Npu,
        Icon::Storage,
        Icon::Battery,
        Icon::Cleanup,
        Icon::Activity,
        Icon::Settings,
        Icon::Search,
        Icon::Plus,
        Icon::Minus,
        Icon::Check,
        Icon::Cross,
        Icon::Alert,
        Icon::Bell,
        Icon::Clock,
        Icon::Play,
        Icon::Download,
        Icon::Upload,
        Icon::Copy,
        Icon::Trash,
        Icon::Calendar,
        Icon::Palette,
        Icon::Rail,
        Icon::Shield,
        Icon::Info,
        Icon::Music,
        Icon::Save,
        Icon::Sliders,
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::ArrowUp,
        Icon::ArrowDown,
        Icon::Brand,
        Icon::Stop,
        Icon::Restart,
        Icon::RestartExplorer,
    ];
}

/// The sidebar icon for one route, shown in both expanded and collapsed states.
pub fn for_page(page: Page) -> Icon {
    match page {
        Page::Overview => Icon::Overview,
        Page::Cpu => Icon::Cpu,
        Page::Memory => Icon::Memory,
        Page::Gpu => Icon::Gpu,
        Page::DiscreteGpu => Icon::Gpu,
        Page::Npu => Icon::Npu,
        Page::Storage => Icon::Storage,
        Page::Battery => Icon::Battery,
        Page::Network => Icon::Activity,
        Page::Usage => Icon::Clock,
        Page::Cleanup => Icon::Cleanup,
        Page::Schedule => Icon::Calendar,
        Page::Activity => Icon::Activity,
        Page::Settings => Icon::Settings,
        Page::About => Icon::Info,
    }
}

/// Draws `icon` inside `bounds` with a consistent stroke weight using the
/// icon style currently active on the canvas.
pub fn draw(canvas: &Canvas<'_>, icon: Icon, bounds: D2D_RECT_F, brush: &ID2D1Brush, stroke: f32) {
    draw_pack(canvas, canvas.icon_pack(), icon, bounds, brush, stroke);
}

/// Draws `icon` in one explicit icon pack, independent of the canvas's active
/// style, so Settings can preview several packs side by side.
pub fn draw_pack(
    canvas: &Canvas<'_>,
    pack: IconPack,
    icon: Icon,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
    stroke: f32,
) {
    match pack {
        IconPack::Lucide => draw_bundled(canvas, &icon_data::LUCIDE, icon, bounds, brush, stroke),
        IconPack::Tabler => draw_bundled(canvas, &icon_data::TABLER, icon, bounds, brush, stroke),
        IconPack::Classic => draw_classic(canvas, icon, bounds, brush, stroke),
    }
}

fn draw_bundled(
    canvas: &Canvas<'_>,
    pack: &[&[IconPath]],
    icon: Icon,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
    stroke: f32,
) {
    let w = width(bounds);
    let h = height(bounds);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let size = w.min(h);
    let left = bounds.left + (w - size) * 0.5;
    let top = bounds.top + (h - size) * 0.5;
    let Some(paths) = pack.get(icon as usize).copied() else {
        draw_classic(canvas, icon, bounds, brush, stroke);
        return;
    };
    for path in paths {
        let points = path.points;
        if points.len() < 4 {
            continue;
        }
        let mut previous = (left + points[0] * size, top + points[1] * size);
        for pair in points[2..].chunks_exact(2) {
            let next = (left + pair[0] * size, top + pair[1] * size);
            canvas.line(previous.0, previous.1, next.0, next.1, stroke, brush);
            previous = next;
        }
        if path.closed {
            canvas.line(
                previous.0,
                previous.1,
                left + points[0] * size,
                top + points[1] * size,
                stroke,
                brush,
            );
        }
    }
}

/// Draws the original hand-built icon used when Classic is selected.
fn draw_classic(
    canvas: &Canvas<'_>,
    icon: Icon,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
    stroke: f32,
) {
    let w = width(bounds);
    let h = height(bounds);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let size = w.min(h);
    let left = bounds.left + (w - size) * 0.5;
    let top = bounds.top + (h - size) * 0.5;
    let point = |x: f32, y: f32| (left + x * size, top + y * size);
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| {
        let (ax, ay) = point(x1, y1);
        let (bx, by) = point(x2, y2);
        canvas.line(ax, ay, bx, by, stroke, brush);
    };
    let poly = |points: &[(f32, f32)]| {
        for pair in points.windows(2) {
            line(pair[0].0, pair[0].1, pair[1].0, pair[1].1);
        }
    };
    let outline = |x: f32, y: f32, x2: f32, y2: f32, radius: f32| {
        let (ax, ay) = point(x, y);
        let (bx, by) = point(x2, y2);
        canvas.stroke_round(rect(ax, ay, bx, by), radius * size, brush, stroke);
    };
    let dot = |cx: f32, cy: f32, radius: f32| {
        let (x, y) = point(cx, cy);
        canvas.fill_circle(x, y, radius * size, brush);
    };
    let circle = |cx: f32, cy: f32, radius: f32| {
        let (x, y) = point(cx, cy);
        canvas.stroke_circle(x, y, radius * size, brush, stroke);
    };

    match icon {
        Icon::Overview => {
            outline(0.14, 0.14, 0.44, 0.44, 0.08);
            outline(0.56, 0.14, 0.86, 0.44, 0.08);
            outline(0.14, 0.56, 0.44, 0.86, 0.08);
            outline(0.56, 0.56, 0.86, 0.86, 0.08);
        }
        Icon::Cpu => {
            outline(0.25, 0.25, 0.75, 0.75, 0.07);
            outline(0.39, 0.39, 0.61, 0.61, 0.04);
            for at in [0.36, 0.5, 0.64] {
                line(at, 0.10, at, 0.25);
                line(at, 0.75, at, 0.90);
                line(0.10, at, 0.25, at);
                line(0.75, at, 0.90, at);
            }
        }
        Icon::Memory => {
            outline(0.10, 0.30, 0.90, 0.70, 0.08);
            for at in [0.26, 0.42, 0.58, 0.74] {
                line(at, 0.38, at, 0.62);
            }
            line(0.30, 0.70, 0.30, 0.84);
            line(0.50, 0.70, 0.50, 0.84);
            line(0.70, 0.70, 0.70, 0.84);
        }
        Icon::Gpu => {
            outline(0.10, 0.20, 0.90, 0.68, 0.07);
            line(0.44, 0.68, 0.56, 0.68);
            line(0.50, 0.68, 0.50, 0.82);
            line(0.30, 0.82, 0.70, 0.82);
            circle(0.50, 0.44, 0.16);
            dot(0.50, 0.44, 0.04);
        }
        Icon::Npu => {
            outline(0.20, 0.20, 0.80, 0.80, 0.08);
            dot(0.38, 0.50, 0.055);
            dot(0.60, 0.38, 0.055);
            dot(0.62, 0.62, 0.055);
            line(0.38, 0.50, 0.60, 0.38);
            line(0.38, 0.50, 0.62, 0.62);
            line(0.12, 0.38, 0.20, 0.38);
            line(0.12, 0.62, 0.20, 0.62);
            line(0.80, 0.38, 0.88, 0.38);
            line(0.80, 0.62, 0.88, 0.62);
            line(0.38, 0.12, 0.38, 0.20);
            line(0.62, 0.12, 0.62, 0.20);
            line(0.38, 0.80, 0.38, 0.88);
            line(0.62, 0.80, 0.62, 0.88);
        }
        Icon::Storage => {
            outline(0.22, 0.10, 0.78, 0.90, 0.10);
            line(0.22, 0.56, 0.78, 0.56);
            dot(0.34, 0.35, 0.035);
            line(0.34, 0.73, 0.66, 0.73);
        }
        Icon::Battery => {
            outline(0.10, 0.32, 0.82, 0.68, 0.08);
            line(0.82, 0.43, 0.90, 0.43);
            line(0.82, 0.57, 0.90, 0.57);
            line(0.90, 0.43, 0.90, 0.57);
            line(0.22, 0.50, 0.40, 0.50);
            line(0.50, 0.50, 0.68, 0.50);
        }
        Icon::Cleanup => {
            poly(&[(0.50, 0.10), (0.57, 0.39), (0.86, 0.46), (0.57, 0.53)]);
            poly(&[(0.50, 0.10), (0.43, 0.39), (0.14, 0.46), (0.43, 0.53)]);
            poly(&[(0.50, 0.82), (0.57, 0.59), (0.50, 0.53), (0.43, 0.59)]);
            line(0.50, 0.53, 0.50, 0.82);
            dot(0.18, 0.78, 0.04);
            dot(0.80, 0.74, 0.035);
            dot(0.74, 0.24, 0.03);
        }
        Icon::Activity => {
            circle(0.50, 0.50, 0.38);
            poly(&[(0.50, 0.26), (0.50, 0.52), (0.68, 0.62)]);
            dot(0.50, 0.50, 0.04);
        }
        Icon::Settings => {
            circle(0.50, 0.50, 0.30);
            circle(0.50, 0.50, 0.12);
            for index in 0..8 {
                let angle = std::f32::consts::TAU * index as f32 / 8.0;
                let inner = 0.38;
                let outer = 0.50;
                let (sin, cos) = angle.sin_cos();
                line(
                    0.50 + cos * inner,
                    0.50 + sin * inner,
                    0.50 + cos * outer,
                    0.50 + sin * outer,
                );
            }
        }
        Icon::Search => {
            circle(0.43, 0.43, 0.26);
            line(0.63, 0.63, 0.86, 0.86);
        }
        Icon::Plus => {
            line(0.20, 0.50, 0.80, 0.50);
            line(0.50, 0.20, 0.50, 0.80);
        }
        Icon::Minus => line(0.20, 0.50, 0.80, 0.50),
        Icon::Check => poly(&[(0.18, 0.52), (0.42, 0.76), (0.84, 0.28)]),
        Icon::Cross => {
            line(0.24, 0.24, 0.76, 0.76);
            line(0.76, 0.24, 0.24, 0.76);
        }
        Icon::Alert => {
            poly(&[(0.50, 0.12), (0.90, 0.84), (0.10, 0.84), (0.50, 0.12)]);
            line(0.50, 0.37, 0.50, 0.58);
            dot(0.50, 0.71, 0.035);
        }
        Icon::Bell => {
            poly(&[(0.22, 0.68), (0.28, 0.56), (0.28, 0.42)]);
            circle(0.50, 0.40, 0.24);
            poly(&[(0.72, 0.42), (0.72, 0.56), (0.78, 0.68), (0.22, 0.68)]);
            line(0.50, 0.10, 0.50, 0.17);
            poly(&[(0.40, 0.80), (0.50, 0.88), (0.60, 0.80)]);
        }
        Icon::Clock => {
            circle(0.50, 0.50, 0.38);
            poly(&[(0.50, 0.27), (0.50, 0.50), (0.68, 0.60)]);
        }
        Icon::Play => poly(&[(0.30, 0.18), (0.78, 0.50), (0.30, 0.82), (0.30, 0.18)]),
        Icon::Download => {
            line(0.50, 0.14, 0.50, 0.62);
            poly(&[(0.30, 0.44), (0.50, 0.64), (0.70, 0.44)]);
            poly(&[(0.16, 0.76), (0.16, 0.86), (0.84, 0.86), (0.84, 0.76)]);
        }
        Icon::Upload => {
            line(0.50, 0.66, 0.50, 0.16);
            poly(&[(0.30, 0.36), (0.50, 0.16), (0.70, 0.36)]);
            poly(&[(0.16, 0.76), (0.16, 0.86), (0.84, 0.86), (0.84, 0.76)]);
        }
        Icon::Copy => {
            outline(0.34, 0.34, 0.84, 0.84, 0.07);
            poly(&[
                (0.66, 0.34),
                (0.66, 0.16),
                (0.16, 0.16),
                (0.16, 0.66),
                (0.34, 0.66),
            ]);
        }
        Icon::Trash => {
            line(0.16, 0.26, 0.84, 0.26);
            poly(&[(0.38, 0.26), (0.40, 0.14), (0.60, 0.14), (0.62, 0.26)]);
            poly(&[(0.26, 0.26), (0.30, 0.86), (0.70, 0.86), (0.74, 0.26)]);
            line(0.44, 0.42, 0.44, 0.72);
            line(0.56, 0.42, 0.56, 0.72);
        }
        Icon::Calendar => {
            outline(0.14, 0.22, 0.86, 0.86, 0.08);
            line(0.14, 0.42, 0.86, 0.42);
            line(0.32, 0.12, 0.32, 0.30);
            line(0.68, 0.12, 0.68, 0.30);
            line(0.34, 0.58, 0.44, 0.58);
            line(0.54, 0.58, 0.64, 0.58);
            line(0.34, 0.72, 0.44, 0.72);
        }
        Icon::Palette => {
            circle(0.50, 0.50, 0.38);
            dot(0.36, 0.40, 0.05);
            dot(0.60, 0.34, 0.05);
            dot(0.68, 0.56, 0.05);
            poly(&[(0.50, 0.88), (0.50, 0.70), (0.40, 0.62)]);
        }
        Icon::Rail => {
            outline(0.36, 0.12, 0.64, 0.88, 0.14);
            circle(0.50, 0.30, 0.06);
            circle(0.50, 0.46, 0.06);
            circle(0.50, 0.62, 0.06);
            dot(0.50, 0.78, 0.035);
        }
        Icon::Shield => {
            poly(&[
                (0.50, 0.10),
                (0.82, 0.24),
                (0.78, 0.58),
                (0.50, 0.88),
                (0.22, 0.58),
                (0.18, 0.24),
                (0.50, 0.10),
            ]);
            poly(&[(0.36, 0.49), (0.47, 0.60), (0.66, 0.40)]);
        }
        Icon::Info => {
            circle(0.50, 0.50, 0.38);
            line(0.50, 0.46, 0.50, 0.68);
            dot(0.50, 0.33, 0.04);
        }
        Icon::Music => {
            poly(&[(0.38, 0.72), (0.38, 0.22), (0.76, 0.14), (0.76, 0.64)]);
            dot(0.28, 0.72, 0.10);
            dot(0.66, 0.64, 0.10);
        }
        Icon::Save => {
            outline(0.14, 0.14, 0.86, 0.86, 0.08);
            outline(0.30, 0.14, 0.68, 0.40, 0.03);
            outline(0.26, 0.54, 0.74, 0.86, 0.03);
            line(0.38, 0.66, 0.62, 0.66);
        }
        Icon::Sliders => {
            line(0.16, 0.28, 0.84, 0.28);
            line(0.16, 0.50, 0.84, 0.50);
            line(0.16, 0.72, 0.84, 0.72);
            dot(0.36, 0.28, 0.07);
            dot(0.66, 0.50, 0.07);
            dot(0.44, 0.72, 0.07);
        }
        Icon::ChevronLeft => poly(&[(0.62, 0.22), (0.34, 0.50), (0.62, 0.78)]),
        Icon::ChevronRight => poly(&[(0.38, 0.22), (0.66, 0.50), (0.38, 0.78)]),
        Icon::ArrowUp => {
            line(0.50, 0.80, 0.50, 0.22);
            poly(&[(0.24, 0.46), (0.50, 0.22), (0.76, 0.46)]);
        }
        Icon::ArrowDown => {
            line(0.50, 0.20, 0.50, 0.78);
            poly(&[(0.24, 0.54), (0.50, 0.78), (0.76, 0.54)]);
        }
        Icon::Brand => {
            poly(&[(0.26, 0.78), (0.26, 0.22), (0.74, 0.78), (0.74, 0.22)]);
        }
        Icon::Stop => {
            // Octagonal stop mark in the same stroked vector style.
            poly(&[
                (0.31, 0.18),
                (0.69, 0.18),
                (0.82, 0.31),
                (0.82, 0.69),
                (0.69, 0.82),
                (0.31, 0.82),
                (0.18, 0.69),
                (0.18, 0.31),
                (0.31, 0.18),
            ]);
            poly(&[
                (0.36, 0.36),
                (0.64, 0.36),
                (0.64, 0.64),
                (0.36, 0.64),
                (0.36, 0.36),
            ]);
        }
        Icon::Restart => {
            // Circular arrow with a gap and an arrowhead at the open end.
            let start = -1.15_f32;
            let end = start + std::f32::consts::TAU * 0.82;
            let radius = 0.29;
            let mut arc = Vec::with_capacity(14);
            for step in 0..=12 {
                let angle = start + (end - start) * step as f32 / 12.0;
                arc.push((0.50 + radius * angle.cos(), 0.50 + radius * angle.sin()));
            }
            poly(&arc);
            let tip_angle = start;
            let tip = (
                0.50 + radius * tip_angle.cos(),
                0.50 + radius * tip_angle.sin(),
            );
            poly(&[
                (tip.0 - 0.10, tip.1 - 0.07),
                tip,
                (tip.0 - 0.01, tip.1 - 0.17),
            ]);
        }
        Icon::RestartExplorer => {
            // Desktop window with a small refresh arrow at the lower right.
            outline(0.14, 0.18, 0.70, 0.72, 0.08);
            line(0.14, 0.36, 0.70, 0.36);
            line(0.27, 0.54, 0.50, 0.54);
            let cx = 0.73;
            let cy = 0.68;
            let radius = 0.17;
            let start = -0.35_f32;
            let end = start + std::f32::consts::TAU * 0.80;
            let mut arc = Vec::with_capacity(10);
            for step in 0..=8 {
                let angle = start + (end - start) * step as f32 / 8.0;
                arc.push((cx + radius * angle.cos(), cy + radius * angle.sin()));
            }
            poly(&arc);
            let tip = (cx + radius * start.cos(), cy + radius * start.sin());
            poly(&[
                (tip.0 - 0.08, tip.1 - 0.05),
                tip,
                (tip.0 - 0.02, tip.1 - 0.11),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_icon_tables_cover_every_icon_with_normalized_points() {
        assert_eq!(Icon::ALL.len(), 39);
        for (index, icon) in Icon::ALL.iter().enumerate() {
            assert_eq!(*icon as usize, index, "icon order must match the tables");
        }
        for (name, table) in [
            ("lucide", &icon_data::LUCIDE[..]),
            ("tabler", &icon_data::TABLER[..]),
        ] {
            assert_eq!(table.len(), Icon::ALL.len(), "{name} table size");
            for (index, paths) in table.iter().enumerate() {
                assert!(!paths.is_empty(), "{name} icon {index} has no paths");
                for path in *paths {
                    assert!(
                        path.points.len() >= 4 && path.points.len() % 2 == 0,
                        "{name} icon {index} has an invalid point count"
                    );
                    for value in path.points {
                        assert!(
                            value.is_finite() && (0.0..=1.0).contains(value),
                            "{name} icon {index} has an out-of-range coordinate {value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn icon_table_order_matches_each_named_table_constant() {
        // Exhaustive match: adding an Icon variant without wiring its named
        // Lucide/Tabler constants fails to compile before this test even runs.
        fn named(icon: Icon) -> (&'static [IconPath], &'static [IconPath]) {
            use icon_data as d;
            match icon {
                Icon::Overview => (d::LUCIDE_OVERVIEW, d::TABLER_OVERVIEW),
                Icon::Cpu => (d::LUCIDE_CPU, d::TABLER_CPU),
                Icon::Memory => (d::LUCIDE_MEMORY, d::TABLER_MEMORY),
                Icon::Gpu => (d::LUCIDE_GPU, d::TABLER_GPU),
                Icon::Npu => (d::LUCIDE_NPU, d::TABLER_NPU),
                Icon::Storage => (d::LUCIDE_STORAGE, d::TABLER_STORAGE),
                Icon::Battery => (d::LUCIDE_BATTERY, d::TABLER_BATTERY),
                Icon::Cleanup => (d::LUCIDE_CLEANUP, d::TABLER_CLEANUP),
                Icon::Activity => (d::LUCIDE_ACTIVITY, d::TABLER_ACTIVITY),
                Icon::Settings => (d::LUCIDE_SETTINGS, d::TABLER_SETTINGS),
                Icon::Search => (d::LUCIDE_SEARCH, d::TABLER_SEARCH),
                Icon::Plus => (d::LUCIDE_PLUS, d::TABLER_PLUS),
                Icon::Minus => (d::LUCIDE_MINUS, d::TABLER_MINUS),
                Icon::Check => (d::LUCIDE_CHECK, d::TABLER_CHECK),
                Icon::Cross => (d::LUCIDE_CROSS, d::TABLER_CROSS),
                Icon::Alert => (d::LUCIDE_ALERT, d::TABLER_ALERT),
                Icon::Bell => (d::LUCIDE_BELL, d::TABLER_BELL),
                Icon::Clock => (d::LUCIDE_CLOCK, d::TABLER_CLOCK),
                Icon::Play => (d::LUCIDE_PLAY, d::TABLER_PLAY),
                Icon::Download => (d::LUCIDE_DOWNLOAD, d::TABLER_DOWNLOAD),
                Icon::Upload => (d::LUCIDE_UPLOAD, d::TABLER_UPLOAD),
                Icon::Copy => (d::LUCIDE_COPY, d::TABLER_COPY),
                Icon::Trash => (d::LUCIDE_TRASH, d::TABLER_TRASH),
                Icon::Calendar => (d::LUCIDE_CALENDAR, d::TABLER_CALENDAR),
                Icon::Palette => (d::LUCIDE_PALETTE, d::TABLER_PALETTE),
                Icon::Rail => (d::LUCIDE_RAIL, d::TABLER_RAIL),
                Icon::Shield => (d::LUCIDE_SHIELD, d::TABLER_SHIELD),
                Icon::Info => (d::LUCIDE_INFO, d::TABLER_INFO),
                Icon::Music => (d::LUCIDE_MUSIC, d::TABLER_MUSIC),
                Icon::Save => (d::LUCIDE_SAVE, d::TABLER_SAVE),
                Icon::Sliders => (d::LUCIDE_SLIDERS, d::TABLER_SLIDERS),
                Icon::ChevronLeft => (d::LUCIDE_CHEVRONLEFT, d::TABLER_CHEVRONLEFT),
                Icon::ChevronRight => (d::LUCIDE_CHEVRONRIGHT, d::TABLER_CHEVRONRIGHT),
                Icon::ArrowUp => (d::LUCIDE_ARROWUP, d::TABLER_ARROWUP),
                Icon::ArrowDown => (d::LUCIDE_ARROWDOWN, d::TABLER_ARROWDOWN),
                Icon::Brand => (d::LUCIDE_BRAND, d::TABLER_BRAND),
                Icon::Stop => (d::LUCIDE_STOP, d::TABLER_STOP),
                Icon::Restart => (d::LUCIDE_RESTART, d::TABLER_RESTART),
                Icon::RestartExplorer => (d::LUCIDE_RESTARTEXPLORER, d::TABLER_RESTARTEXPLORER),
            }
        }
        for icon in Icon::ALL {
            let (lucide_named, tabler_named) = named(icon);
            assert!(
                std::ptr::eq(icon_data::LUCIDE[icon as usize], lucide_named),
                "LUCIDE slot for {icon:?} changed"
            );
            assert!(
                std::ptr::eq(icon_data::TABLER[icon as usize], tabler_named),
                "TABLER slot for {icon:?} changed"
            );
        }
    }
}
