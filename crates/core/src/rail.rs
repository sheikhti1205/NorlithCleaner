//! The hidden edge rail's geometry, timing and activation rules.
//!
//! Everything here is arithmetic on rectangles and milliseconds, so the
//! placement, the activator zone and the dwell/grace/retract timing can be
//! proven without a screen. The app crate turns the placements into physical
//! window rectangles and draws with the same numbers.

use crate::settings::{RailEdge, RAIL_POSITION_DEFAULT_PERCENT};

/* ── The rail's measured geometry, in rail-DIPs ───────────────────────────── */

pub const SLAB_WIDTH_DIP: f32 = 68.0;
pub const SLAB_HEIGHT_DIP: f32 = 320.0;
pub const SLAB_CORNER_DIP: f32 = SLAB_WIDTH_DIP / 2.0;
pub const EDGE_GAP_DIP: f32 = 0.0;
pub const FIRST_RING_DIP: f32 = 51.0;
pub const RING_PITCH_DIP: f32 = 101.0;
pub const RING_COUNT: usize = 3;
pub const RING_RADIUS_DIP: f32 = 19.5;
pub const RING_STROKE_DIP: f32 = 4.0;
pub const RING_OUTER_DIP: f32 = 43.0;
pub const GLYPH_SIZE_DIP: f32 = 18.0;
pub const PERCENT_DROP_DIP: f32 = 37.0;
pub const PERCENT_SIZE_DIP: f32 = 15.0;
pub const DISC_DIAMETER_DIP: f32 = 54.0;
pub const DISC_GAP_SLAB_DIP: f32 = 10.0;
pub const DISC_GAP_DIP: f32 = 8.0;
pub const CARD_WIDTH_DIP: f32 = 220.0;
pub const CARD_HEIGHT_DIP: f32 = 138.0;
pub const CARD_GAP_DIP: f32 = 12.0;
pub const MUSIC_WIDTH_DIP: f32 = 264.0;
pub const MUSIC_HEIGHT_DIP: f32 = 205.0;
pub const SHEET_WIDTH_DIP: f32 = 200.0;
pub const SHEET_HEIGHT_DIP: f32 = 114.0;
pub const DISC_PANEL_GAP_DIP: f32 = 18.0;

pub const GRIP_SPACE_DIP: f32 = DISC_DIAMETER_DIP + DISC_GAP_SLAB_DIP;
/// Reserve both lower slots even when playback stops.
pub const STACK_HEIGHT_DIP: f32 =
    GRIP_SPACE_DIP + SLAB_HEIGHT_DIP + GRIP_SPACE_DIP + DISC_GAP_DIP + DISC_DIAMETER_DIP;

/// How far inboard from the screen edge the rail window reaches. Wide enough
/// for the widest panel plus the slab.
pub const REACH_DIP: f32 = 392.0;
/// How much farther inboard a fallback disc sits than a centred disc below
/// the slab.
const INBOARD_DISC_SHIFT_DIP: f32 =
    (SLAB_WIDTH_DIP - DISC_DIAMETER_DIP) / 2.0 + DISC_GAP_SLAB_DIP + DISC_DIAMETER_DIP;
/// Half the 1 DIP stroke the renderer centres on panel outlines.
const PANEL_INK_PAD_DIP: f32 = 0.5;
pub const REVEAL_MS: u64 = 350;

/* ── Activation and motion timing, in milliseconds ────────────────────────── */

/// Depth of the invisible activation zone at the work-area edge, in monitor DIPs.
pub const ACTIVATOR_DEPTH_DIP: f32 = 8.0;
/// The zone is never shorter than this on screen.
pub const ACTIVATOR_MIN_HEIGHT_DIP: f32 = 120.0;
/// The pointer must stay in the zone this long before anything appears.
pub const DWELL_MS: u64 = 80;
/// How long the pointer may leave the rail before it starts retracting.
pub const CLOSE_GRACE_MS: u64 = 350;
/// The retract takes this long, then the window hides.
pub const RETRACT_MS: u64 = 140;
/// Within this distance of the activator the pointer is polled at 30 Hz.
pub const NEAR_EDGE_DIP: f32 = 160.0;
/// Cursor poll period while the pointer is far away (10 Hz).
pub const POLL_FAR_MS: u64 = 100;
/// Cursor poll period while the pointer is near the edge or the rail is open (30 Hz).
pub const POLL_NEAR_MS: u64 = 33;
/// Frame period while something is moving.
pub const FRAME_MS: u64 = 16;

/// Bounded timing values the Settings page may override for the activation
/// state machine. Defaults match the reviewed constants above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailTiming {
    pub dwell_ms: u64,
    pub close_grace_ms: u64,
    pub retract_ms: u64,
}

impl Default for RailTiming {
    fn default() -> Self {
        RailTiming {
            dwell_ms: DWELL_MS,
            close_grace_ms: CLOSE_GRACE_MS,
            retract_ms: RETRACT_MS,
        }
    }
}

/// Default glow length for the arrival light, in milliseconds.
pub const GLOW_LENGTH_MS: u64 = 300;
/// How long the balloon swell takes.
pub const BALLOON_MS: u64 = 430;
/// The four arrival variants the review mock exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailVariant {
    Balloon,
    Slide,
    Fade,
    GlowOnly,
}

/// How each rail ring draws its reading: the default ring arc, a minimal bar,
/// or a trend line over recent samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailVisualStyle {
    Ring,
    Bar,
    Graph,
}

impl RailVisualStyle {
    pub const ALL: [RailVisualStyle; 3] = [
        RailVisualStyle::Ring,
        RailVisualStyle::Bar,
        RailVisualStyle::Graph,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RailVisualStyle::Ring => "Ring",
            RailVisualStyle::Bar => "Bar",
            RailVisualStyle::Graph => "Graph",
        }
    }

    pub fn parse(value: &str) -> RailVisualStyle {
        match value.trim().to_ascii_lowercase().as_str() {
            "bar" | "bars" => RailVisualStyle::Bar,
            "graph" | "trend" => RailVisualStyle::Graph,
            _ => RailVisualStyle::Ring,
        }
    }
}

/// The six readings the rail can show, in their default order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailMetric {
    Cpu,
    Gpu,
    Memory,
    Disk,
    Battery,
    Network,
}

impl RailMetric {
    pub const COUNT: usize = 6;
    pub const ALL: [RailMetric; Self::COUNT] = [
        RailMetric::Cpu,
        RailMetric::Gpu,
        RailMetric::Memory,
        RailMetric::Disk,
        RailMetric::Battery,
        RailMetric::Network,
    ];

    pub fn index(self) -> usize {
        match self {
            RailMetric::Cpu => 0,
            RailMetric::Gpu => 1,
            RailMetric::Memory => 2,
            RailMetric::Disk => 3,
            RailMetric::Battery => 4,
            RailMetric::Network => 5,
        }
    }

    pub fn from_index(index: usize) -> Option<RailMetric> {
        Self::ALL.get(index).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            RailMetric::Cpu => "CPU",
            RailMetric::Gpu => "GPU",
            RailMetric::Memory => "Memory",
            RailMetric::Disk => "Disk",
            RailMetric::Battery => "Battery",
            RailMetric::Network => "Network",
        }
    }

    pub fn parse(value: &str) -> Option<RailMetric> {
        match value.trim().to_ascii_lowercase().as_str() {
            "cpu" | "processor" => Some(RailMetric::Cpu),
            "gpu" | "graphics" => Some(RailMetric::Gpu),
            "memory" | "ram" => Some(RailMetric::Memory),
            "disk" | "storage" => Some(RailMetric::Disk),
            "battery" | "power" => Some(RailMetric::Battery),
            "network" | "net" => Some(RailMetric::Network),
            _ => None,
        }
    }
}

impl RailVariant {
    pub const ALL: [RailVariant; 4] = [
        RailVariant::Balloon,
        RailVariant::Slide,
        RailVariant::Fade,
        RailVariant::GlowOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RailVariant::Balloon => "Balloon",
            RailVariant::Slide => "Slide",
            RailVariant::Fade => "Fade",
            RailVariant::GlowOnly => "Glow only",
        }
    }

    pub fn parse(value: &str) -> RailVariant {
        match value.trim().to_ascii_lowercase().as_str() {
            "slide" => RailVariant::Slide,
            "fade" => RailVariant::Fade,
            "glowonly" | "glow-only" | "glow only" => RailVariant::GlowOnly,
            _ => RailVariant::Balloon,
        }
    }
}

/* ── Rectangles ───────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, width: f32, height: f32) -> RectF {
        RectF {
            left,
            top,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.left + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    pub fn centre_x(&self) -> f32 {
        self.left + self.width / 2.0
    }

    pub fn centre_y(&self) -> f32 {
        self.top + self.height / 2.0
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right() && y >= self.top && y <= self.bottom()
    }

    pub fn grow(&self, margin: f32) -> RectF {
        RectF::new(
            self.left - margin,
            self.top - margin,
            self.width + margin * 2.0,
            self.height + margin * 2.0,
        )
    }
}

/* ── Placement ────────────────────────────────────────────────────────────── */

/// The rail laid out for one monitor's work area.
///
/// Fields in rail-DIPs are relative to the work area's top-left corner, so the
/// drawing code can use them unchanged. Physical fields are screen coordinates
/// in pixels, ready for `SetWindowPos` and the cursor poll.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailLayout {
    pub edge: RailEdge,
    /// Physical pixels per rail-DIP: monitor DPI scale times the rail size scale.
    pub scale: f32,
    /// Monitor DPI / 96.
    pub dpi_scale: f32,
    /// Rail size scale: rail width in DIPs divided by 68.
    pub rail_scale: f32,
    /// Physical pixels per popup DIP: like [`RailLayout::scale`] but never
    /// smaller than the default rail size so popup text stays readable when
    /// the rail itself is shrunk.
    pub panel_scale: f32,
    pub work: RectF,
    pub slab: RectF,
    pub ring_centres: [(f32, f32); RING_COUNT],
    pub music_disc: RectF,
    pub settings_disc: RectF,
    /// The window in physical screen pixels.
    pub window: RectF,
    /// The 8 DIP activation zone in physical screen pixels.
    pub activator: RectF,
    /// The work area's size in rail-DIPs.
    pub work_width_rail: f32,
    pub work_height_rail: f32,
    /// The work area's size in popup-DIPs.
    pub panel_work_width: f32,
    pub panel_work_height: f32,
    /// Whether the music disc is present; auto-hide removes it until media plays.
    pub music_visible: bool,
}

impl RailLayout {
    pub fn compute(work: RectF, dpi: f32, rail_size_dip: u32, edge: RailEdge) -> RailLayout {
        Self::compute_at(
            work,
            dpi,
            rail_size_dip,
            edge,
            RAIL_POSITION_DEFAULT_PERCENT,
        )
    }

    /// Computes the rail layout at a persisted vertical position percentage
    /// with the music disc visible, matching the full stack.
    pub fn compute_at(
        work: RectF,
        dpi: f32,
        rail_size_dip: u32,
        edge: RailEdge,
        rail_position_percent: u8,
    ) -> RailLayout {
        Self::compute_at_with_music(work, dpi, rail_size_dip, edge, rail_position_percent, true)
    }

    /// Computes the rail layout with or without the music disc. When hidden,
    /// the settings disc moves into the music slot so no blank gap remains.
    pub fn compute_at_with_music(
        work: RectF,
        dpi: f32,
        rail_size_dip: u32,
        edge: RailEdge,
        rail_position_percent: u8,
        music_visible: bool,
    ) -> RailLayout {
        Self::compute_scaled(
            work,
            dpi,
            rail_size_dip as f32,
            edge,
            rail_position_percent,
            music_visible,
        )
    }

    pub fn compute_scaled(
        work: RectF,
        dpi: f32,
        rail_size_dip: f32,
        edge: RailEdge,
        rail_position_percent: u8,
        music_visible: bool,
    ) -> RailLayout {
        let dpi_scale = (dpi / 96.0).max(0.5);
        let rail_scale = rail_size_dip.clamp(34.0, 68.0) / SLAB_WIDTH_DIP;
        let fallback_reach = REACH_DIP + INBOARD_DISC_SHIFT_DIP;
        let compact = work.height < (STACK_HEIGHT_DIP + 2.0) * dpi_scale
            && work.width >= fallback_reach * dpi_scale;
        let stack_height = if compact {
            GRIP_SPACE_DIP + SLAB_HEIGHT_DIP + SLAB_CORNER_DIP
        } else {
            STACK_HEIGHT_DIP
        };
        let reach = if compact { fallback_reach } else { REACH_DIP };
        let max_scale = (work.height / (stack_height + 2.0))
            .min(work.width / reach)
            .max(0.001);
        let scale = (dpi_scale * rail_scale).min(max_scale);
        let panel_scale = (dpi_scale * rail_scale.max(0.75))
            .min(work.width / reach)
            .min(work.height / (MUSIC_HEIGHT_DIP + 2.0))
            .max(0.001);
        let work_width_rail = work.width / scale;
        let work_height_rail = work.height / scale;
        let panel_work_width = work.width / panel_scale;
        let panel_work_height = work.height / panel_scale;

        let travel = (work_height_rail - stack_height - 2.0).max(0.0);
        let rail_top =
            GRIP_SPACE_DIP + 1.0 + travel * rail_position_percent.min(100) as f32 / 100.0;

        let slab_left = match edge {
            RailEdge::Right => work_width_rail - EDGE_GAP_DIP - SLAB_WIDTH_DIP,
            RailEdge::Left => EDGE_GAP_DIP,
        };
        let slab = RectF::new(slab_left, rail_top, SLAB_WIDTH_DIP, SLAB_HEIGHT_DIP);

        let ring_x = slab_left + SLAB_WIDTH_DIP / 2.0;
        let mut ring_centres = [(0.0, 0.0); RING_COUNT];
        for (index, centre) in ring_centres.iter_mut().enumerate() {
            *centre = (
                ring_x,
                rail_top + FIRST_RING_DIP + RING_PITCH_DIP * index as f32,
            );
        }

        let (disc_left, settings_top) = if compact {
            // The approved slab still fits but the normal stack below it does
            // not. Keep the slab at its edge and lay both 54 DIP discs beside
            // it on the inboard side, centred on the slab's height.
            let left = match edge {
                RailEdge::Right => slab.left - DISC_GAP_SLAB_DIP - DISC_DIAMETER_DIP,
                RailEdge::Left => slab.right() + DISC_GAP_SLAB_DIP,
            };
            let pair_height = DISC_DIAMETER_DIP * 2.0 + DISC_GAP_DIP;
            (left, slab.top + (SLAB_HEIGHT_DIP - pair_height) / 2.0)
        } else {
            (
                slab_left + (SLAB_WIDTH_DIP - DISC_DIAMETER_DIP) / 2.0,
                rail_top + SLAB_HEIGHT_DIP + DISC_GAP_SLAB_DIP,
            )
        };
        let music_top = settings_top + DISC_DIAMETER_DIP + DISC_GAP_DIP;
        let settings_disc = RectF::new(
            disc_left,
            settings_top,
            DISC_DIAMETER_DIP,
            DISC_DIAMETER_DIP,
        );
        let music_disc = if music_visible {
            RectF::new(disc_left, music_top, DISC_DIAMETER_DIP, DISC_DIAMETER_DIP)
        } else {
            settings_disc
        };

        // Fixed edge strip: size and position changes never move the HWND.
        let window_width = (reach * dpi_scale).ceil().min(work.width).max(1.0);
        let window_height = work.height.max(1.0);
        let window_left = match edge {
            RailEdge::Right => work.right() - window_width,
            RailEdge::Left => work.left,
        };
        let window = RectF::new(
            window_left.floor(),
            work.top.floor(),
            (window_left + window_width).ceil() - window_left.floor(),
            (work.top + window_height).ceil() - work.top.floor(),
        );

        // The activator sits on the work-area edge itself, never on the slab.
        let depth = ACTIVATOR_DEPTH_DIP * dpi_scale;
        let zone_height = (SLAB_HEIGHT_DIP * scale).max(ACTIVATOR_MIN_HEIGHT_DIP * dpi_scale);
        let zone_top = work.top + slab.top * scale;
        let activator = match edge {
            RailEdge::Right => RectF::new(work.right() - depth, zone_top, depth, zone_height),
            RailEdge::Left => RectF::new(work.left, zone_top, depth, zone_height),
        };

        RailLayout {
            edge,
            scale,
            dpi_scale,
            rail_scale,
            panel_scale,
            work,
            slab,
            ring_centres,
            music_disc,
            settings_disc,
            window,
            activator,
            work_width_rail,
            work_height_rail,
            panel_work_width,
            panel_work_height,
            music_visible,
        }
    }

    pub fn travel(&self) -> f32 {
        let stack = if self.discs_inboard() {
            GRIP_SPACE_DIP + SLAB_HEIGHT_DIP + SLAB_CORNER_DIP
        } else {
            STACK_HEIGHT_DIP
        };
        (self.work_height_rail - stack - 2.0).max(0.0)
    }

    /// Keep sub-percent movement during a drag; only the saved value is quantised.
    pub fn move_to(&mut self, fraction: f32) {
        let top = GRIP_SPACE_DIP + 1.0 + fraction.clamp(0.0, 1.0) * self.travel();
        let dy = top - self.slab.top;
        self.slab.top = top;
        for centre in &mut self.ring_centres {
            centre.1 += dy;
        }
        self.music_disc.top += dy;
        self.settings_disc.top += dy;
        self.activator.top = self.work.top + top * self.scale;
    }

    /// Converts a work-area rail-DIP point to physical screen pixels.
    pub fn to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.work.left + x * self.scale,
            self.work.top + y * self.scale,
        )
    }

    /// Converts a physical screen point to work-area rail-DIPs.
    pub fn from_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (
            (x - self.work.left) / self.scale,
            (y - self.work.top) / self.scale,
        )
    }

    /// Converts a popup-DIP point into physical screen pixels.
    pub fn to_panel_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.work.left + x * self.panel_scale,
            self.work.top + y * self.panel_scale,
        )
    }

    /// Converts a work-area rail-DIP point into the popup coordinate space
    /// where panels keep a readable minimum scale.
    pub fn to_panel_point(&self, x: f32, y: f32) -> (f32, f32) {
        let ratio = self.scale / self.panel_scale;
        (x * ratio, y * ratio)
    }

    /// Converts a work-area rail-DIP rectangle into popup coordinates.
    pub fn to_panel_rect(&self, area: RectF) -> RectF {
        let (left, top) = self.to_panel_point(area.left, area.top);
        let width = area.width * self.scale / self.panel_scale;
        let height = area.height * self.scale / self.panel_scale;
        RectF::new(left, top, width, height)
    }

    /// The bounds of the slab and both separate discs, in rail-DIPs.
    fn rail_bounds(&self) -> RectF {
        let left = self
            .slab
            .left
            .min(self.music_disc.left)
            .min(self.settings_disc.left);
        let top = self
            .slab
            .top
            .min(self.grip_rect().top)
            .min(self.music_disc.top)
            .min(self.settings_disc.top);
        let right = self
            .slab
            .right()
            .max(self.music_disc.right())
            .max(self.settings_disc.right());
        let bottom = self
            .slab
            .bottom()
            .max(self.music_disc.bottom())
            .max(self.settings_disc.bottom());
        RectF::new(left, top, right - left, bottom - top)
    }

    /// How far the pointer is from the open rail, in monitor DIPs.
    pub fn distance_to_rail(&self, x: f32, y: f32) -> f32 {
        let bounds = self.rail_bounds();
        let nearest_x = x.clamp(bounds.left, bounds.right());
        let nearest_y = y.clamp(bounds.top, bounds.bottom());
        let dx = (x - nearest_x) * self.scale / self.dpi_scale;
        let dy = (y - nearest_y) * self.scale / self.dpi_scale;
        (dx * dx + dy * dy).sqrt()
    }
}

/* ── Panels beside the slab ───────────────────────────────────────────────── */

/// Which panel floats beside the rail, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailPanel {
    None,
    Card(usize),
    Music,
    Sheet,
}

impl RailLayout {
    fn discs_inboard(&self) -> bool {
        self.music_disc.right() < self.slab.left || self.music_disc.left > self.slab.right()
    }

    /// The card beside a ring, centred on it and clamped inside the work area.
    /// Coordinates are in popup-DIPs, mapped through [`RailLayout::panel_scale`].
    pub fn card_rect(&self, ring: usize) -> RectF {
        let height = CARD_HEIGHT_DIP;
        let pad = PANEL_INK_PAD_DIP;
        let (_, ring_y) = self.to_panel_point(0.0, self.ring_centres[ring.min(RING_COUNT - 1)].1);
        let top = (ring_y - height / 2.0)
            .min(self.panel_work_height - height - pad)
            .max(pad);
        let bounds = self.rail_bounds();
        let (bounds_left, _) = self.to_panel_point(bounds.left, 0.0);
        let (bounds_right, _) = self.to_panel_point(bounds.right(), 0.0);
        let left = match self.edge {
            RailEdge::Right => bounds_left - CARD_GAP_DIP - CARD_WIDTH_DIP,
            RailEdge::Left => bounds_right + CARD_GAP_DIP,
        };
        let left = left.clamp(0.0, (self.panel_work_width - CARD_WIDTH_DIP).max(0.0));
        RectF::new(left, top, CARD_WIDTH_DIP, height)
    }

    fn panel_disc_rect(&self, disc: RectF) -> RectF {
        self.to_panel_rect(disc)
    }

    /// The music panel beside the music disc, offset by the disc gap rule.
    pub fn music_rect(&self) -> RectF {
        let height = MUSIC_HEIGHT_DIP;
        let disc = self.panel_disc_rect(self.music_disc);
        let top = (disc.centre_y() - height / 2.0)
            .min(self.panel_work_height - height - PANEL_INK_PAD_DIP)
            .max(PANEL_INK_PAD_DIP);
        let gap = DISC_PANEL_GAP_DIP;
        let left = match self.edge {
            RailEdge::Right => disc.left - gap - MUSIC_WIDTH_DIP,
            RailEdge::Left => disc.right() + gap,
        };
        let left = left.clamp(0.0, (self.panel_work_width - MUSIC_WIDTH_DIP).max(0.0));
        RectF::new(left, top, MUSIC_WIDTH_DIP, height)
    }

    /// The controls sheet beside the settings disc.
    pub fn sheet_rect(&self) -> RectF {
        let height = SHEET_HEIGHT_DIP;
        let disc = self.panel_disc_rect(self.settings_disc);
        let top = (disc.centre_y() - height / 2.0)
            .min(self.panel_work_height - height - PANEL_INK_PAD_DIP)
            .max(PANEL_INK_PAD_DIP);
        let gap = DISC_PANEL_GAP_DIP;
        let left = match self.edge {
            RailEdge::Right => disc.left - gap - SHEET_WIDTH_DIP,
            RailEdge::Left => disc.right() + gap,
        };
        let left = left.clamp(0.0, (self.panel_work_width - SHEET_WIDTH_DIP).max(0.0));
        RectF::new(left, top, SHEET_WIDTH_DIP, height)
    }

    /// Which ring contains a rail-DIP point, allowing the whole 43 DIP face.
    pub fn ring_at(&self, x: f32, y: f32) -> Option<usize> {
        for (index, (cx, cy)) in self.ring_centres.iter().enumerate() {
            let dx = x - cx;
            let dy = y - cy;
            if dx * dx + dy * dy <= (RING_OUTER_DIP / 2.0) * (RING_OUTER_DIP / 2.0) {
                return Some(index);
            }
        }
        None
    }

    /// The strip at the foot of the slab that pages through rail items when
    /// more than three are enabled.
    pub fn scroll_strip(&self) -> RectF {
        RectF::new(
            self.slab.left,
            self.slab.bottom() - 22.0,
            SLAB_WIDTH_DIP,
            22.0,
        )
    }

    /// Whether a rail-DIP point lands on the rail scroll affordance.
    pub fn in_scroll_strip(&self, x: f32, y: f32) -> bool {
        self.in_slab(x, y) && self.scroll_strip().contains(x, y)
    }

    /// The detached move bubble above the slab, in rail-DIPs.
    pub fn grip_rect(&self) -> RectF {
        RectF::new(
            self.slab.centre_x() - DISC_DIAMETER_DIP / 2.0,
            self.slab.top - GRIP_SPACE_DIP,
            DISC_DIAMETER_DIP,
            DISC_DIAMETER_DIP,
        )
    }

    /// Whether a rail-DIP point lands on the drag grip.
    pub fn in_grip(&self, x: f32, y: f32) -> bool {
        Self::in_disc(self.grip_rect(), x, y)
    }

    fn in_disc(area: RectF, x: f32, y: f32) -> bool {
        (x - area.centre_x()).hypot(y - area.centre_y()) <= area.width / 2.0
    }

    /// Distance from the edge along two tangent quarter circles.
    pub fn shoulder_depth(y: f32) -> f32 {
        let r = SLAB_CORNER_DIP;
        let d = y.clamp(-r, r);
        let arc = (r * r - (r - d.abs()).powi(2)).max(0.0).sqrt();
        r + d.signum() * arc
    }

    pub fn contour(&self) -> [(f32, f32); 98] {
        // Sample more densely at the horizontal tangents of the two quarter circles.
        std::array::from_fn(|i| {
            let upper = i < 49;
            let t = (if upper { i } else { 97 - i }) as f32 / 24.0 - 1.0;
            let y = t * t.abs() * SLAB_CORNER_DIP;
            let depth = Self::shoulder_depth(y);
            let x = match self.edge {
                RailEdge::Right => self.slab.right() - depth,
                RailEdge::Left => self.slab.left + depth,
            };
            (
                x,
                if upper {
                    self.slab.top + y
                } else {
                    self.slab.bottom() - y
                },
            )
        })
    }

    pub fn in_slab(&self, x: f32, y: f32) -> bool {
        let y = (y - self.slab.top).min(self.slab.bottom() - y);
        let depth = match self.edge {
            RailEdge::Right => self.slab.right() - x,
            RailEdge::Left => x - self.slab.left,
        };
        y > -SLAB_CORNER_DIP && depth >= 0.0 && depth <= Self::shoulder_depth(y)
    }

    pub fn in_music_disc(&self, x: f32, y: f32) -> bool {
        self.music_visible && Self::in_disc(self.music_disc, x, y)
    }

    pub fn in_settings_disc(&self, x: f32, y: f32) -> bool {
        Self::in_disc(self.settings_disc, x, y)
    }

    /// Whether a rail-DIP point keeps the rail open: anywhere over its column
    /// (slab, discs and the gaps between them) or over the open panel.
    pub fn keeps_open(&self, x: f32, y: f32, panel: RailPanel) -> bool {
        let column = self.rail_bounds().grow(8.0);
        if column.contains(x, y) {
            return true;
        }
        let (px, py) = self.to_panel_point(x, y);
        let area = match panel {
            RailPanel::Card(ring) => self.card_rect(ring),
            RailPanel::Music => self.music_rect(),
            RailPanel::Sheet => self.sheet_rect(),
            RailPanel::None => return false,
        };
        // Only the keep-open region bridges the gap. Never intercept clicks there.
        let column = self.to_panel_rect(column);
        py >= area.top
            && py <= area.bottom()
            && px >= area.left.min(column.left)
            && px <= area.right().max(column.right())
    }
}

/* ── Activation state machine ─────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Hidden,
    Armed,
    Open,
    Closing,
}

/// Retarget from the displayed point on one timeline, not the original open time.
#[derive(Default)]
pub struct Reveal {
    start: u64,
    from: u64,
    direction: Option<Phase>,
}

impl Reveal {
    pub fn update(&mut self, now: u64, phase: Phase, retract: u64, reduced: bool) -> u64 {
        let elapsed = now.saturating_sub(self.start);
        let position = match self.direction {
            Some(Phase::Open) => self.from.saturating_add(elapsed).min(REVEAL_MS),
            Some(Phase::Closing) => self
                .from
                .saturating_sub(elapsed.saturating_mul(self.from) / retract.max(1)),
            _ => 0,
        };
        let position = match phase {
            Phase::Open if reduced => REVEAL_MS,
            Phase::Hidden | Phase::Armed => 0,
            Phase::Closing if reduced || retract == 0 => 0,
            _ => position,
        };
        if self.direction != Some(phase) || reduced {
            self.direction = Some(phase);
            self.start = now;
            self.from = position;
        }
        position
    }
}

/// What one poll of the pointer saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerInput {
    pub in_zone: bool,
    pub button_down: bool,
    pub suppressed: bool,
    pub over_taskbar: bool,
    pub keep_open: bool,
}

impl PointerInput {
    pub fn idle() -> PointerInput {
        PointerInput {
            in_zone: false,
            button_down: false,
            suppressed: false,
            over_taskbar: false,
            keep_open: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    phase: Phase,
    phase_since_ms: u64,
    opened_at_ms: Option<u64>,
    outside_since_ms: Option<u64>,
}

impl Machine {
    pub const fn new() -> Machine {
        Machine {
            phase: Phase::Hidden,
            phase_since_ms: 0,
            opened_at_ms: None,
            outside_since_ms: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// When the current Open started, for the entrance animation clock.
    pub fn opened_at_ms(&self) -> Option<u64> {
        self.opened_at_ms
    }

    pub fn phase_since_ms(&self) -> u64 {
        self.phase_since_ms
    }

    /// Advances the machine to `now_ms` using the reviewed default timing.
    /// The result is the phase afterwards.
    pub fn tick(&mut self, now_ms: u64, input: PointerInput) -> Phase {
        self.tick_with_timing(now_ms, input, RailTiming::default())
    }

    /// Advances the machine to `now_ms` with user-configured timing values.
    pub fn tick_with_timing(
        &mut self,
        now_ms: u64,
        input: PointerInput,
        timing: RailTiming,
    ) -> Phase {
        if input.suppressed {
            self.hide(now_ms);
            return self.phase;
        }

        match self.phase {
            Phase::Hidden => {
                if input.in_zone && !input.button_down && !input.over_taskbar {
                    self.phase = Phase::Armed;
                    self.phase_since_ms = now_ms;
                }
            }
            Phase::Armed => {
                if !input.in_zone || input.button_down || input.over_taskbar {
                    self.hide(now_ms);
                } else if now_ms.saturating_sub(self.phase_since_ms) >= timing.dwell_ms {
                    self.phase = Phase::Open;
                    self.phase_since_ms = now_ms;
                    self.opened_at_ms = Some(now_ms);
                    self.outside_since_ms = None;
                }
            }
            Phase::Open => {
                if input.keep_open {
                    self.outside_since_ms = None;
                } else {
                    let since = *self.outside_since_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(since) >= timing.close_grace_ms {
                        self.phase = Phase::Closing;
                        self.phase_since_ms = now_ms;
                    }
                }
            }
            Phase::Closing => {
                if input.keep_open && now_ms.saturating_sub(self.phase_since_ms) < timing.retract_ms
                {
                    self.phase = Phase::Open;
                    self.phase_since_ms = now_ms;
                    self.outside_since_ms = None;
                } else if now_ms.saturating_sub(self.phase_since_ms) >= timing.retract_ms {
                    self.hide(now_ms);
                }
            }
        }

        self.phase
    }

    fn hide(&mut self, now_ms: u64) {
        self.phase = Phase::Hidden;
        self.phase_since_ms = now_ms;
        self.opened_at_ms = None;
        self.outside_since_ms = None;
    }
}

impl Default for Machine {
    fn default() -> Self {
        Machine::new()
    }
}

/* ── Easing ───────────────────────────────────────────────────────────────── */

pub fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

pub fn ease_out(t: f32) -> f32 {
    let t = clamp01(t);
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in(t: f32) -> f32 {
    let t = clamp01(t);
    t * t * t
}

pub fn ease_in_out(t: f32) -> f32 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn ease_out_back(t: f32, overshoot: f32) -> f32 {
    let t = clamp01(t);
    1.0 + (overshoot + 1.0) * (t - 1.0).powi(3) + overshoot * (t - 1.0).powi(2)
}

/* ── Tests ────────────────────────────────────────────────────────────────── */

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> RectF {
        RectF::new(0.0, 0.0, 1920.0, 1040.0)
    }

    #[test]
    fn the_right_rail_meets_the_work_edge_at_the_scale_in_force() {
        let layout = RailLayout::compute(work(), 96.0, 51, RailEdge::Right);
        assert!((layout.scale - 0.75).abs() < 0.0001);
        assert!((layout.slab.width - 68.0).abs() < 0.001);
        assert!((layout.slab.height - 320.0).abs() < 0.001);
        assert!((layout.work_width_rail - layout.slab.right() - EDGE_GAP_DIP).abs() < 0.001);

        let (screen_x, _) = layout.to_screen(layout.slab.left, 0.0);
        assert!((layout.work.right() - (screen_x + layout.slab.width * layout.scale)).abs() < 0.01);
    }

    #[test]
    fn the_left_rail_is_the_mirror_of_the_right_one() {
        let right = RailLayout::compute(work(), 96.0, 51, RailEdge::Right);
        let left = RailLayout::compute(work(), 96.0, 51, RailEdge::Left);
        assert!((left.slab.left - EDGE_GAP_DIP).abs() < 0.001);
        assert!((right.slab.top - left.slab.top).abs() < 0.001);
        assert!((left.window.left - 0.0).abs() < 0.001);
        assert!(right.window.left > 1500.0);
    }

    #[test]
    fn rings_and_discs_follow_the_measured_pitch() {
        let layout = RailLayout::compute(work(), 96.0, 51, RailEdge::Right);
        for index in 1..RING_COUNT {
            let step = layout.ring_centres[index].1 - layout.ring_centres[index - 1].1;
            assert!((step - RING_PITCH_DIP).abs() < 0.001);
        }
        assert!((layout.ring_centres[0].1 - layout.slab.top - FIRST_RING_DIP).abs() < 0.001);
        assert!(
            (layout.settings_disc.top - layout.slab.bottom() - DISC_GAP_SLAB_DIP).abs() < 0.001
        );
        assert!(
            (layout.music_disc.top - layout.settings_disc.bottom() - DISC_GAP_DIP).abs() < 0.001
        );
        assert!((layout.music_disc.centre_x() - layout.slab.centre_x()).abs() < 0.001);
    }

    #[test]
    fn music_visibility_does_not_move_the_body_or_grip() {
        let full = RailLayout::compute_at_with_music(work(), 96.0, 51, RailEdge::Right, 50, true);
        let hidden =
            RailLayout::compute_at_with_music(work(), 96.0, 51, RailEdge::Right, 50, false);
        assert!(full.music_visible);
        assert!(!hidden.music_visible);
        assert_eq!(full.slab, hidden.slab);
        assert_eq!(full.grip_rect(), hidden.grip_rect());
        assert!(!hidden.in_music_disc(
            hidden.settings_disc.centre_x(),
            hidden.settings_disc.centre_y()
        ));
        assert_eq!(hidden.music_disc, hidden.settings_disc);
        assert!(
            (hidden.settings_disc.top - hidden.slab.bottom() - DISC_GAP_SLAB_DIP).abs() < 0.001
        );
        assert_eq!(full.settings_disc, hidden.settings_disc);
    }

    #[test]
    fn physical_scale_follows_the_monitor_dpi() {
        let layout = RailLayout::compute(work(), 144.0, 68, RailEdge::Right);
        assert!((layout.dpi_scale - 1.5).abs() < 0.0001);
        assert!((layout.scale - 1.5).abs() < 0.0001);
        assert!((layout.activator.width - 12.0).abs() < 0.01);
        let (x, _) = layout.to_screen(layout.slab.left, 0.0);
        assert!((layout.work.right() - (x + layout.slab.width * layout.scale)).abs() < 0.01);
    }

    #[test]
    fn resizing_keeps_integer_bounds_and_transparent_gaps() {
        let work = RectF::new(-1920.0, -91.0, 1920.0, 1080.0);
        for edge in [RailEdge::Left, RailEdge::Right] {
            for dpi in [96.0, 120.0, 144.0, 168.0, 192.0] {
                let window = RailLayout::compute(work, dpi, 34, edge).window;
                for size in 34..=68 {
                    let layout = RailLayout::compute(work, dpi, size, edge);
                    assert_eq!(window, layout.window);
                    assert_eq!(window.width.fract(), 0.0);
                    assert_eq!(layout.ring_centres.len(), 3);
                    let grip = layout.grip_rect();
                    assert!(grip.bottom() < layout.slab.top);
                    assert!(layout.in_grip(grip.centre_x(), grip.centre_y()));
                    assert!(!layout.in_grip(grip.left, grip.top));
                    assert!(!layout.in_slab(layout.slab.centre_x(), layout.slab.top - 3.0));
                    let panel = layout.music_rect();
                    let disc = layout.to_panel_rect(layout.music_disc);
                    let x = match edge {
                        RailEdge::Left => (disc.right() + panel.left) / 2.0,
                        RailEdge::Right => (disc.left + panel.right()) / 2.0,
                    };
                    let ratio = layout.panel_scale / layout.scale;
                    assert!(layout.keeps_open(
                        x * ratio,
                        disc.centre_y() * ratio,
                        RailPanel::Music
                    ));
                }
            }
        }
    }

    #[test]
    fn the_activator_sits_on_the_work_edge_not_on_the_slab() {
        let layout = RailLayout::compute(work(), 96.0, 51, RailEdge::Right);
        assert!((layout.activator.right() - layout.work.right()).abs() < 0.001);
        assert!((layout.activator.width - 8.0).abs() < 0.001);
        assert!((layout.activator.top - layout.slab.top * layout.scale).abs() < 0.01);
        assert!((layout.activator.height - layout.slab.height * layout.scale).abs() < 0.01);
        assert!(layout.activator.left > layout.to_screen(layout.slab.left, 0.0).0);
    }

    #[test]
    fn short_work_areas_keep_the_rail_inside_the_work_area() {
        let layout = RailLayout::compute(
            RectF::new(0.0, 0.0, 1366.0, 640.0),
            96.0,
            51,
            RailEdge::Right,
        );
        assert!(layout.slab.top >= 0.0);
        assert!(
            layout.slab.bottom() + DISC_GAP_SLAB_DIP + DISC_DIAMETER_DIP * 2.0 + DISC_GAP_DIP
                <= 640.0 / layout.scale + 0.01
        );
        assert!(layout.window.top >= 0.0);
        assert!(layout.window.bottom() <= 640.0 + 0.01);
    }

    #[test]
    fn the_music_command_stays_reachable_when_the_full_rail_cannot_fit() {
        // 1366x696 usable pixels at 150% with the 68 DIP rail: the stack is
        // taller than the work area while the slab and grip still fit, so the
        // slab stays at its edge and both 54 DIP discs sit inboard alongside it,
        // with every panel's ink inside the work area and extended surface.
        let work = RectF::new(0.0, 0.0, 1366.0, 696.0);
        let eps = 0.01_f32;
        let mut disc_tops = [(0.0_f32, 0.0_f32); 2];
        for (index, edge) in [RailEdge::Left, RailEdge::Right].into_iter().enumerate() {
            let layout = RailLayout::compute(work, 144.0, 68, edge);
            assert!((layout.scale - 1.5).abs() < 0.0001);
            assert!((layout.slab.width - SLAB_WIDTH_DIP).abs() < 0.001);
            assert!((layout.slab.height - SLAB_HEIGHT_DIP).abs() < 0.001);

            let check_inside = |area: RectF, name: &str| {
                let (left, top) = layout.to_screen(area.left, area.top);
                let (right, bottom) = layout.to_screen(area.right(), area.bottom());
                assert!(
                    left >= work.left - eps
                        && top >= work.top - eps
                        && right <= work.right() + eps
                        && bottom <= work.bottom() + eps,
                    "{edge:?}: {name} ({left}, {top})-({right}, {bottom}) is outside the work area {work:?}"
                );
                assert!(
                    left >= layout.window.left - eps
                        && top >= layout.window.top - eps
                        && right <= layout.window.right() + eps
                        && bottom <= layout.window.bottom() + eps,
                    "{edge:?}: {name} ({left}, {top})-({right}, {bottom}) is outside the rail window {:?}",
                    layout.window
                );
            };
            let check_inside_panel = |area: RectF, name: &str| {
                let (left, top) = layout.to_panel_screen(area.left, area.top);
                let (right, bottom) = layout.to_panel_screen(area.right(), area.bottom());
                assert!(
                    left >= work.left - eps
                        && top >= work.top - eps
                        && right <= work.right() + eps
                        && bottom <= work.bottom() + eps,
                    "{edge:?}: {name} ({left}, {top})-({right}, {bottom}) is outside the work area {work:?}"
                );
                assert!(
                    left >= layout.window.left - eps
                        && top >= layout.window.top - eps
                        && right <= layout.window.right() + eps
                        && bottom <= layout.window.bottom() + eps,
                    "{edge:?}: {name} ({left}, {top})-({right}, {bottom}) is outside the rail window {:?}",
                    layout.window
                );
            };
            check_inside(layout.slab, "slab ink");
            check_inside(layout.grip_rect(), "move bubble");
            check_inside(layout.music_disc, "music disc");
            check_inside(layout.settings_disc, "settings disc");
            let music_disc = layout.to_panel_rect(layout.music_disc);
            let settings_disc = layout.to_panel_rect(layout.settings_disc);
            check_inside_panel(
                layout.music_rect().grow(PANEL_INK_PAD_DIP),
                "music panel ink",
            );
            check_inside_panel(layout.sheet_rect().grow(PANEL_INK_PAD_DIP), "sheet ink");
            for ring in 0..RING_COUNT {
                let card = layout.card_rect(ring);
                let name = format!("ring {ring} card ink");
                check_inside_panel(card.grow(PANEL_INK_PAD_DIP), &name);
                match edge {
                    RailEdge::Right => {
                        assert!(card.right() <= music_disc.left - CARD_GAP_DIP + eps);
                        assert!(card.right() <= settings_disc.left - CARD_GAP_DIP + eps);
                    }
                    RailEdge::Left => {
                        assert!(card.left >= music_disc.right() + CARD_GAP_DIP - eps);
                        assert!(card.left >= settings_disc.right() + CARD_GAP_DIP - eps);
                    }
                }
            }

            for disc in [layout.music_disc, layout.settings_disc] {
                assert!((disc.width - DISC_DIAMETER_DIP).abs() < 0.001);
                assert!((disc.height - DISC_DIAMETER_DIP).abs() < 0.001);
                assert!(disc.width > 0.0 && disc.height > 0.0);
            }
            let gap = DISC_GAP_SLAB_DIP;
            match edge {
                RailEdge::Right => {
                    assert!((layout.slab.left - layout.music_disc.right() - gap).abs() < 0.001);
                    assert!((layout.slab.left - layout.settings_disc.right() - gap).abs() < 0.001);
                }
                RailEdge::Left => {
                    assert!((layout.music_disc.left - layout.slab.right() - gap).abs() < 0.001);
                    assert!((layout.settings_disc.left - layout.slab.right() - gap).abs() < 0.001);
                }
            }
            assert!(
                (layout.music_disc.top - layout.settings_disc.bottom() - DISC_GAP_DIP).abs()
                    < 0.001
            );
            disc_tops[index] = (layout.music_disc.top, layout.settings_disc.top);

            for (disc, is_music) in [(layout.music_disc, true), (layout.settings_disc, false)] {
                let (screen_x, screen_y) = layout.to_screen(disc.centre_x(), disc.centre_y());
                let (x, y) = layout.from_screen(screen_x, screen_y);
                assert!((x - disc.centre_x()).abs() < eps);
                assert!((y - disc.centre_y()).abs() < eps);
                if is_music {
                    assert!(layout.in_music_disc(x, y) && !layout.in_settings_disc(x, y));
                } else {
                    assert!(layout.in_settings_disc(x, y) && !layout.in_music_disc(x, y));
                }
                assert!(!layout.in_slab(x, y));
                assert!(layout.distance_to_rail(x, y) <= eps);
                for panel in [RailPanel::None, RailPanel::Music, RailPanel::Sheet] {
                    assert!(layout.keeps_open(x, y, panel));
                }
            }

            let gap_x = match edge {
                RailEdge::Right => (layout.music_disc.right() + layout.slab.left) / 2.0,
                RailEdge::Left => (layout.slab.right() + layout.music_disc.left) / 2.0,
            };
            let gap_y = layout.music_disc.centre_y();
            assert!(layout.keeps_open(gap_x, gap_y, RailPanel::None));
            let disc_gap_y = (layout.settings_disc.bottom() + layout.music_disc.top) / 2.0;
            assert!(layout.keeps_open(layout.music_disc.centre_x(), disc_gap_y, RailPanel::None));
            let (outside_x, outside_y) = match edge {
                RailEdge::Right => (layout.music_disc.left - 100.0, gap_y),
                RailEdge::Left => (layout.music_disc.right() + 100.0, gap_y),
            };
            assert!(!layout.keeps_open(outside_x, outside_y, RailPanel::None));
            assert!(layout.distance_to_rail(outside_x, outside_y) > 0.0);
        }
        assert!((disc_tops[0].0 - disc_tops[1].0).abs() < 0.001);
        assert!((disc_tops[0].1 - disc_tops[1].1).abs() < 0.001);
    }

    #[test]
    fn popup_panels_keep_a_readable_scale_when_the_rail_is_small() {
        let work = RectF::new(0.0, 0.0, 1920.0, 1040.0);
        let eps = 0.01_f32;
        for edge in [RailEdge::Left, RailEdge::Right] {
            let small = RailLayout::compute(work, 96.0, 34, edge);
            let default = RailLayout::compute(work, 96.0, 51, edge);
            assert!((small.scale - 0.5).abs() < 0.001);
            assert!((small.panel_scale - 0.75).abs() < 0.001);
            assert!((small.panel_scale - default.panel_scale).abs() < 0.001);
            assert!((small.card_rect(0).width - CARD_WIDTH_DIP).abs() < 0.001);
            assert!((small.music_rect().width - MUSIC_WIDTH_DIP).abs() < 0.001);
            for ring in 0..RING_COUNT {
                let card = small.card_rect(ring);
                let centre = (
                    (card.centre_x() * small.panel_scale / small.scale),
                    (card.centre_y() * small.panel_scale / small.scale),
                );
                assert!(small.keeps_open(centre.0, centre.1, RailPanel::Card(ring)));
                let (left, top) = small.to_panel_screen(card.left, card.top);
                let (right, bottom) = small.to_panel_screen(card.right(), card.bottom());
                assert!(left >= small.window.left - eps && top >= small.window.top - eps);
                assert!(
                    right <= small.window.right() + eps && bottom <= small.window.bottom() + eps
                );
                assert!(left >= work.left - eps && top >= work.top - eps);
                assert!(right <= work.right() + eps && bottom <= work.bottom() + eps);
            }
            for area in [small.music_rect(), small.sheet_rect()] {
                let (left, top) = small.to_panel_screen(area.left, area.top);
                let (right, bottom) = small.to_panel_screen(area.right(), area.bottom());
                assert!(left >= small.window.left - eps && top >= small.window.top - eps);
                assert!(
                    right <= small.window.right() + eps && bottom <= small.window.bottom() + eps
                );
                assert!(left >= work.left - eps && top >= work.top - eps);
                assert!(right <= work.right() + eps && bottom <= work.bottom() + eps);
            }
        }
    }

    #[test]
    fn a_pointer_has_to_dwell_eighty_milliseconds_before_waking_the_rail() {
        let mut machine = Machine::new();
        let enter = PointerInput {
            in_zone: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick(1000, enter), Phase::Armed);
        assert_eq!(machine.tick(1079, enter), Phase::Armed);
        assert_eq!(machine.tick(1080, enter), Phase::Open);
        assert_eq!(machine.opened_at_ms(), Some(1080));
    }

    #[test]
    fn leaving_the_zone_before_the_dwell_ends_cancels_with_nothing_shown() {
        let mut machine = Machine::new();
        let enter = PointerInput {
            in_zone: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick(0, enter), Phase::Armed);
        assert_eq!(machine.tick(40, PointerInput::idle()), Phase::Hidden);
        assert_eq!(machine.tick(120, enter), Phase::Armed);
        assert_eq!(machine.tick(240, enter), Phase::Open);
    }

    #[test]
    fn a_held_button_or_the_taskbar_never_wakes_the_rail() {
        let mut machine = Machine::new();
        let pressed = PointerInput {
            in_zone: true,
            button_down: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick(0, pressed), Phase::Hidden);
        assert_eq!(machine.tick(200, pressed), Phase::Hidden);

        let taskbar = PointerInput {
            in_zone: true,
            over_taskbar: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick(300, taskbar), Phase::Hidden);
    }

    #[test]
    fn staying_open_keeps_the_rail_and_leaving_retracts_it_after_the_grace() {
        let mut machine = Machine::new();
        let enter = PointerInput {
            in_zone: true,
            keep_open: true,
            ..PointerInput::idle()
        };
        machine.tick(0, enter);
        assert_eq!(machine.tick(80, enter), Phase::Open);
        assert_eq!(machine.tick(2000, enter), Phase::Open);

        let inside = PointerInput {
            keep_open: true,
            ..PointerInput::idle()
        };
        // Re-entry before the grace ends cancels the close.
        assert_eq!(machine.tick(1000, PointerInput::idle()), Phase::Open);
        assert_eq!(machine.tick(1349, PointerInput::idle()), Phase::Open);
        assert_eq!(machine.tick(1349, inside), Phase::Open);
        assert_eq!(machine.tick(2000, PointerInput::idle()), Phase::Open);
        assert_eq!(machine.tick(2349, PointerInput::idle()), Phase::Open);
        assert_eq!(machine.tick(2350, PointerInput::idle()), Phase::Closing);
        assert_eq!(machine.tick(2489, PointerInput::idle()), Phase::Closing);
        assert_eq!(machine.tick(2490, PointerInput::idle()), Phase::Hidden);
        assert_eq!(machine.opened_at_ms(), None);
    }

    #[test]
    fn suppression_hides_the_rail_at_once() {
        let mut machine = Machine::new();
        let enter = PointerInput {
            in_zone: true,
            keep_open: true,
            ..PointerInput::idle()
        };
        machine.tick(0, enter);
        assert_eq!(machine.tick(80, enter), Phase::Open);
        let suppressed = PointerInput {
            suppressed: true,
            keep_open: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick(100, suppressed), Phase::Hidden);
    }

    #[test]
    fn the_gaps_between_slab_and_discs_keep_the_rail_open() {
        let layout = RailLayout::compute(work(), 96.0, 51, RailEdge::Right);
        let cx = layout.slab.centre_x();
        let gap_y = (layout.slab.bottom() + layout.music_disc.top) / 2.0;
        assert!(layout.keeps_open(cx, gap_y, RailPanel::None));
        let disc_gap_y = (layout.music_disc.bottom() + layout.settings_disc.top) / 2.0;
        assert!(layout.keeps_open(cx, disc_gap_y, RailPanel::None));
        assert!(!layout.keeps_open(cx, layout.slab.top - 120.0, RailPanel::None));
    }

    #[test]
    fn custom_activation_timing_controls_dwell_grace_and_retract() {
        let mut machine = Machine::new();
        let custom = RailTiming {
            dwell_ms: 200,
            close_grace_ms: 600,
            retract_ms: 300,
        };
        let enter = PointerInput {
            in_zone: true,
            keep_open: true,
            ..PointerInput::idle()
        };
        assert_eq!(machine.tick_with_timing(0, enter, custom), Phase::Armed);
        assert_eq!(machine.tick_with_timing(199, enter, custom), Phase::Armed);
        assert_eq!(machine.tick_with_timing(200, enter, custom), Phase::Open);
        assert_eq!(
            machine.tick_with_timing(1000, PointerInput::idle(), custom),
            Phase::Open
        );
        assert_eq!(
            machine.tick_with_timing(1599, PointerInput::idle(), custom),
            Phase::Open
        );
        assert_eq!(
            machine.tick_with_timing(1600, PointerInput::idle(), custom),
            Phase::Closing
        );
        assert_eq!(
            machine.tick_with_timing(1899, PointerInput::idle(), custom),
            Phase::Closing
        );
        assert_eq!(
            machine.tick_with_timing(1900, PointerInput::idle(), custom),
            Phase::Hidden
        );
    }

    #[test]
    fn reversing_a_retraction_resumes_at_the_visible_frame() {
        let mut reveal = Reveal::default();
        reveal.update(10, Phase::Open, 140, false);
        assert_eq!(reveal.update(360, Phase::Open, 140, false), REVEAL_MS);
        reveal.update(400, Phase::Closing, 140, false);
        let half = reveal.update(470, Phase::Open, 140, false);
        assert_eq!(half, REVEAL_MS / 2);
        assert_eq!(reveal.update(480, Phase::Open, 140, false), half + 10);
        assert_eq!(reveal.update(481, Phase::Open, 140, true), REVEAL_MS);
        assert_eq!(reveal.update(482, Phase::Closing, 140, true), 0);
    }

    #[test]
    fn the_balloon_easing_overshoots_and_returns_to_one() {
        assert!((ease_out_back(0.0, 1.0) - 0.0).abs() < 0.001);
        assert!((ease_out_back(1.0, 1.0) - 1.0).abs() < 0.001);
        assert!(ease_out_back(0.7, 1.0) > 1.0);
        assert!((ease_out(1.0) - 1.0).abs() < 0.001);
        assert!((ease_in_out(0.5) - 0.5).abs() < 0.001);
    }

    #[test]
    fn the_variants_round_trip_through_their_names() {
        for variant in RailVariant::ALL {
            assert_eq!(RailVariant::parse(variant.name()), variant);
        }
    }
}
