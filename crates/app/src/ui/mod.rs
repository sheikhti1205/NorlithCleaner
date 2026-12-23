//! Shared dashboard shell: page registry, measured layout, scroll containers
//! and the drawing for the sidebar, topbar, search frame and placeholder pages.
//!
//! One layout model feeds painting and hit testing. Page modules and the host
//! wiring compose these helpers instead of recalculating shell geometry.

pub mod a11y;
pub mod charts;
pub mod dialogs;
pub mod focus;
pub mod icon_data;
pub mod icons;
pub mod motion;
pub mod pages;
pub mod search;
pub mod tokens;
pub mod widgets;

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::state::Page;
use crate::ui::focus::FocusId;
use crate::ui::icons::{draw as draw_icon, Icon};
use crate::ui::tokens::{
    MIN_CLIENT_HEIGHT_DIP, MIN_CLIENT_WIDTH_DIP, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_DIALOG,
    RADIUS_SMALL, SIDEBAR_COLLAPSED, SIDEBAR_EXPANDED, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5,
    SPACE_6, TOPBAR_HEIGHT, TYPE_BODY, TYPE_CAPTION, TYPE_MICRO, TYPE_SECTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, contains, expand, height, inset, rect, width, Canvas, ScrollbarGeometry, TextAlign,
};

/// Number of routes in the registry, equal to the `Page` variant count.
pub const PAGE_COUNT: usize = 15;

/// Sidebar grouping from the dashboard plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageGroup {
    Monitor,
    Maintain,
    App,
}

impl PageGroup {
    pub const ALL: [PageGroup; 3] = [PageGroup::Monitor, PageGroup::Maintain, PageGroup::App];

    pub fn label(self) -> &'static str {
        match self {
            PageGroup::Monitor => "Monitor",
            PageGroup::Maintain => "Maintain",
            PageGroup::App => "App",
        }
    }
}

/// One sidebar entry: its page, group, visible label, collapsed code and focus id.
#[derive(Clone, Copy, Debug)]
pub struct PageEntry {
    pub page: Page,
    pub group: PageGroup,
    pub label: &'static str,
    pub short: &'static str,
    pub focus: FocusId,
}

/// The nine routes in discriminant and sidebar order.
pub const PAGE_REGISTRY: [PageEntry; PAGE_COUNT] = [
    PageEntry {
        page: Page::Overview,
        group: PageGroup::Monitor,
        label: "Overview",
        short: "Ov",
        focus: FocusId::new("nav-overview"),
    },
    PageEntry {
        page: Page::Cpu,
        group: PageGroup::Monitor,
        label: "CPU",
        short: "CPU",
        focus: FocusId::new("nav-cpu"),
    },
    PageEntry {
        page: Page::Memory,
        group: PageGroup::Monitor,
        label: "Memory",
        short: "Mem",
        focus: FocusId::new("nav-memory"),
    },
    PageEntry {
        page: Page::Gpu,
        group: PageGroup::Monitor,
        label: "GPU & devices",
        short: "GPU",
        focus: FocusId::new("nav-gpu"),
    },
    PageEntry {
        page: Page::DiscreteGpu,
        group: PageGroup::Monitor,
        label: "Discrete GPU",
        short: "dGPU",
        focus: FocusId::new("nav-discrete-gpu"),
    },
    PageEntry {
        page: Page::Npu,
        group: PageGroup::Monitor,
        label: "NPU",
        short: "NPU",
        focus: FocusId::new("nav-npu"),
    },
    PageEntry {
        page: Page::Storage,
        group: PageGroup::Monitor,
        label: "Storage",
        short: "Sto",
        focus: FocusId::new("nav-storage"),
    },
    PageEntry {
        page: Page::Battery,
        group: PageGroup::Monitor,
        label: "Battery",
        short: "Bat",
        focus: FocusId::new("nav-battery"),
    },
    PageEntry {
        page: Page::Network,
        group: PageGroup::Monitor,
        label: "Network",
        short: "Net",
        focus: FocusId::new("nav-network"),
    },
    PageEntry {
        page: Page::Usage,
        group: PageGroup::Monitor,
        label: "Usage history",
        short: "Use",
        focus: FocusId::new("nav-usage"),
    },
    PageEntry {
        page: Page::Cleanup,
        group: PageGroup::Maintain,
        label: "Cleanup",
        short: "Cln",
        focus: FocusId::new("nav-cleanup"),
    },
    PageEntry {
        page: Page::Schedule,
        group: PageGroup::Maintain,
        label: "Schedule",
        short: "Sch",
        focus: FocusId::new("nav-schedule"),
    },
    PageEntry {
        page: Page::Activity,
        group: PageGroup::Maintain,
        label: "Activity",
        short: "Act",
        focus: FocusId::new("nav-activity"),
    },
    PageEntry {
        page: Page::Settings,
        group: PageGroup::App,
        label: "Settings",
        short: "Set",
        focus: FocusId::new("nav-settings"),
    },
    PageEntry {
        page: Page::About,
        group: PageGroup::App,
        label: "About",
        short: "Abt",
        focus: FocusId::new("nav-about"),
    },
];

/// Looks up one page's registry entry.
pub fn page_entry(page: Page) -> &'static PageEntry {
    &PAGE_REGISTRY[page.index()]
}

/// Sidebar visibility and runtime label context.
///
/// The discrete GPU route is only shown when Windows classified a discrete
/// adapter. When it is shown, its label is the runtime adapter name; the
/// generic page label is used only when that name is empty.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SidebarPages {
    discrete_label: Option<String>,
}

impl SidebarPages {
    /// Every static page visible, including the generic discrete route.
    pub fn all_pages() -> Self {
        Self::with_discrete_name(Page::DiscreteGpu.title())
    }

    /// No discrete route; the original sidebar layout is kept unchanged.
    pub fn without_discrete_gpu() -> Self {
        Self {
            discrete_label: None,
        }
    }

    /// Shows the discrete route labelled with a runtime adapter name.
    pub fn with_discrete_name(name: &str) -> Self {
        let trimmed = name.trim();
        let label = if trimmed.is_empty() {
            Page::DiscreteGpu.title()
        } else {
            trimmed
        };
        Self {
            discrete_label: Some(label.to_string()),
        }
    }

    /// `None` hides the discrete route; `Some(name)` shows it.
    pub fn from_discrete_name(name: Option<&str>) -> Self {
        match name {
            Some(name) => Self::with_discrete_name(name),
            None => Self::without_discrete_gpu(),
        }
    }

    pub fn shows(&self, page: Page) -> bool {
        page != Page::DiscreteGpu || self.discrete_label.is_some()
    }

    /// Sidebar and header label for a page: runtime adapter name for the
    /// discrete route, the normal page title otherwise.
    pub fn label_for(&self, page: Page) -> &str {
        if page == Page::DiscreteGpu {
            self.discrete_label
                .as_deref()
                .unwrap_or_else(|| Page::DiscreteGpu.title())
        } else {
            page.title()
        }
    }

    pub fn visible_entries(&self) -> impl Iterator<Item = &'static PageEntry> + '_ {
        Page::ALL
            .into_iter()
            .filter(move |page| self.shows(*page))
            .map(page_entry)
    }

    pub fn visible_count(&self) -> usize {
        self.visible_entries().count()
    }

    pub fn visible_index(&self, page: Page) -> Option<usize> {
        self.visible_entries().position(|entry| entry.page == page)
    }

    pub fn visible_at(&self, index: usize) -> Option<&'static PageEntry> {
        self.visible_entries().nth(index)
    }
}

/// Resolves a requested page to a visible route: a hidden discrete page falls
/// back to the GPU & devices page.
pub fn resolve_visible_page(page: Page, pages: &SidebarPages) -> Page {
    if pages.shows(page) {
        page
    } else {
        Page::Gpu
    }
}

/// Fits a sidebar row's label to the width available for text.
pub fn fitted_sidebar_label(pages: &SidebarPages, page: Page, available_width: f32) -> String {
    charts::fit_text(pages.label_for(page), available_width, TYPE_BODY)
}

/// Which paint dispatch a route currently uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRoute {
    /// Drawn by the existing paint seam until the page module replaces it.
    Legacy,
    /// Drawn as an honest shared placeholder card.
    Placeholder,
}

/// Paint fallback for routes whose dedicated module is not built yet.
pub fn page_route(page: Page) -> PageRoute {
    match page {
        Page::Overview | Page::Cleanup | Page::Settings | Page::About => PageRoute::Legacy,
        Page::Cpu
        | Page::Memory
        | Page::Gpu
        | Page::DiscreteGpu
        | Page::Npu
        | Page::Storage
        | Page::Battery
        | Page::Network
        | Page::Usage
        | Page::Schedule
        | Page::Activity => PageRoute::Placeholder,
    }
}

/// Focus order of the persistent shell chrome for the visible pages.
pub fn shell_focus_order_for(sidebar: &SidebarPages) -> Vec<FocusId> {
    let mut order = Vec::with_capacity(sidebar.visible_count() + 2);
    order.push(FocusId::new("sidebar-brand"));
    for entry in sidebar.visible_entries() {
        order.push(entry.focus);
    }
    order.push(FocusId::new("topbar-search"));
    order
}

/// Focus order of the shell with every static page visible.
pub fn shell_focus_order() -> Vec<FocusId> {
    shell_focus_order_for(&SidebarPages::all_pages())
}

/// Measured shell geometry for a client size and sidebar state.
#[derive(Clone, Copy, Debug)]
pub struct ShellLayout {
    pub width: f32,
    pub height: f32,
    pub sidebar_collapsed: bool,
    /// Sidebar expansion progress, 0 collapsed and 1 expanded.
    pub sidebar_expansion: f32,
    pub sidebar: D2D_RECT_F,
    pub topbar: D2D_RECT_F,
    pub content: D2D_RECT_F,
    pub brand_button: D2D_RECT_F,
    pub search_button: D2D_RECT_F,
    pub search_palette: D2D_RECT_F,
    pub scrollbar_track: D2D_RECT_F,
}

/// Computes the shell layout once from the real client bounds.
pub fn shell_layout(width: f32, height: f32, sidebar_collapsed: bool) -> ShellLayout {
    let expansion = if sidebar_collapsed { 0.0 } else { 1.0 };
    shell_layout_with_expansion(width, height, sidebar_collapsed, expansion)
}

/// Computes the measured shell layout at a sidebar expansion progress.
pub fn shell_layout_with_expansion(
    width: f32,
    height: f32,
    sidebar_collapsed: bool,
    sidebar_expansion: f32,
) -> ShellLayout {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    let expansion = if sidebar_expansion.is_finite() {
        sidebar_expansion.clamp(0.0, 1.0)
    } else if sidebar_collapsed {
        0.0
    } else {
        1.0
    };
    let sidebar_span = SIDEBAR_EXPANDED - SIDEBAR_COLLAPSED;
    let sidebar_width = (SIDEBAR_COLLAPSED + sidebar_span * expansion).min(width);
    let sidebar = rect(0.0, 0.0, sidebar_width, height);
    let topbar_height = TOPBAR_HEIGHT.min(height);
    let topbar = rect(sidebar_width, 0.0, width, topbar_height);
    let content = rect(sidebar_width, topbar_height, width, height);

    let collapsed_brand = 36.0_f32.min(sidebar_width);
    let expanded_brand = (sidebar_width - SPACE_6).max(collapsed_brand);
    let brand_width = collapsed_brand + (expanded_brand - collapsed_brand) * expansion;
    let brand_left = ((sidebar_width - brand_width) / 2.0).max(0.0);
    let brand_top = 10.0_f32.min(height);
    let brand_bottom = 46.0_f32.min(height).max(brand_top);
    let brand_button = rect(
        brand_left,
        brand_top,
        brand_left + brand_width,
        brand_bottom,
    );

    let search_size = 36.0_f32
        .min((width - sidebar_width).max(0.0))
        .min(topbar_height);
    let search_top = ((topbar_height - search_size) / 2.0).max(0.0);
    let search_right = (width - SPACE_3).max(sidebar_width + search_size);
    let search_left = (search_right - search_size).max(sidebar_width);
    let search_button = rect(
        search_left,
        search_top,
        search_right,
        search_top + search_size,
    );

    let palette_width = 520.0_f32.min((width - SPACE_6 * 2.0).max(0.0));
    let palette_height = 360.0_f32.min((height - topbar_height - SPACE_6 * 2.0).max(0.0));
    let palette_left = ((width - palette_width) / 2.0).max(0.0);
    let palette_top = (topbar_height + SPACE_4).min((height - palette_height).max(0.0));
    let search_palette = rect(
        palette_left,
        palette_top,
        palette_left + palette_width,
        palette_top + palette_height,
    );

    let viewport = inset(content, crate::ui::tokens::PAGE_PADDING, SPACE_5);
    let scrollbar_track = rect(
        (viewport.right - 8.0).max(viewport.left),
        viewport.top,
        viewport.right,
        viewport.bottom,
    );

    ShellLayout {
        width,
        height,
        sidebar_collapsed,
        sidebar_expansion: expansion,
        sidebar,
        topbar,
        content,
        brand_button,
        search_button,
        search_palette,
        scrollbar_track,
    }
}

/// The padded viewport inside the content region that pages scroll in.
pub fn content_viewport(layout: &ShellLayout) -> D2D_RECT_F {
    inset(layout.content, crate::ui::tokens::PAGE_PADDING, SPACE_5)
}

/// Fixed geometry of the sidebar items and group headers.
#[derive(Clone, Copy, Debug)]
pub struct SidebarGeometry {
    pub brand: D2D_RECT_F,
    pub headers: [D2D_RECT_F; 3],
    pub items: [D2D_RECT_F; PAGE_COUNT],
}

const SIDEBAR_ITEM_HEIGHT: f32 = 36.0;
const SIDEBAR_HEADER_HEIGHT: f32 = 18.0;

fn mix_rect(from: D2D_RECT_F, to: D2D_RECT_F, t: f32) -> D2D_RECT_F {
    rect(
        from.left + (to.left - from.left) * t,
        from.top + (to.top - from.top) * t,
        from.right + (to.right - from.right) * t,
        from.bottom + (to.bottom - from.bottom) * t,
    )
}

/// Computes sidebar row rectangles from the same shell layout painting uses.
pub fn sidebar_geometry(layout: &ShellLayout) -> SidebarGeometry {
    sidebar_geometry_for(layout, &SidebarPages::all_pages())
}

/// Computes sidebar row rectangles for the visible pages.
pub fn sidebar_geometry_for(layout: &ShellLayout, pages: &SidebarPages) -> SidebarGeometry {
    sidebar_geometry_scrolled_for(layout, 0.0, pages)
}

/// Computes sidebar row rectangles at a scroll offset below the brand header.
pub fn sidebar_geometry_scrolled(layout: &ShellLayout, scroll: f32) -> SidebarGeometry {
    sidebar_geometry_scrolled_for(layout, scroll, &SidebarPages::all_pages())
}

/// Computes sidebar row rectangles for the visible pages at a scroll offset.
pub fn sidebar_geometry_scrolled_for(
    layout: &ShellLayout,
    scroll: f32,
    pages: &SidebarPages,
) -> SidebarGeometry {
    let scroll = if scroll.is_finite() {
        scroll.max(0.0)
    } else {
        0.0
    };
    let empty = rect(0.0, 0.0, 0.0, 0.0);
    let mut headers = [empty; 3];
    let mut collapsed_items = [empty; PAGE_COUNT];
    let mut expanded_items = [empty; PAGE_COUNT];
    let brand = layout.brand_button;

    let collapsed_left = brand
        .left
        .min((layout.sidebar.right - brand.left - SPACE_2).max(0.0));
    let collapsed_right = (layout.sidebar.right - collapsed_left).max(collapsed_left);
    let mut collapsed_y = brand.bottom + SPACE_3 - scroll;
    for entry in pages.visible_entries() {
        let item = rect(
            collapsed_left,
            collapsed_y,
            collapsed_right,
            collapsed_y + SIDEBAR_ITEM_HEIGHT,
        );
        collapsed_items[entry.page.index()] = item;
        collapsed_y = item.bottom + SPACE_1;
    }

    let left = (brand.left + SPACE_2).max(SPACE_3);
    let right = (layout.sidebar.right - SPACE_3).max(left);
    let header_left = left + SPACE_1;
    let header_right = right;
    let mut y = brand.bottom + SPACE_3 + SPACE_1 - scroll;
    let mut current_group: Option<PageGroup> = None;
    let mut header_index = 0usize;
    for entry in pages.visible_entries() {
        if current_group != Some(entry.group) {
            if current_group.is_some() {
                y += SPACE_2;
            }
            if header_index < headers.len() {
                headers[header_index] =
                    rect(header_left, y, header_right, y + SIDEBAR_HEADER_HEIGHT);
            }
            header_index += 1;
            y += SIDEBAR_HEADER_HEIGHT + SPACE_1;
            current_group = Some(entry.group);
        }
        let item = rect(left, y, right, y + SIDEBAR_ITEM_HEIGHT);
        expanded_items[entry.page.index()] = item;
        y = item.bottom + SPACE_1;
    }

    let expansion = if layout.sidebar_expansion.is_finite() {
        layout.sidebar_expansion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mix = |from: D2D_RECT_F, to: D2D_RECT_F| {
        rect(
            from.left + (to.left - from.left) * expansion,
            from.top + (to.top - from.top) * expansion,
            from.right + (to.right - from.right) * expansion,
            from.bottom + (to.bottom - from.bottom) * expansion,
        )
    };
    let mut items = [empty; PAGE_COUNT];
    for index in 0..PAGE_COUNT {
        items[index] = mix(collapsed_items[index], expanded_items[index]);
    }
    SidebarGeometry {
        brand,
        headers,
        items,
    }
}

/// Largest useful vertical scroll of the sidebar list at this size.
pub fn sidebar_max_scroll(layout: &ShellLayout) -> f32 {
    sidebar_max_scroll_for(layout, &SidebarPages::all_pages())
}

/// Largest useful vertical scroll of the visible sidebar list.
pub fn sidebar_max_scroll_for(layout: &ShellLayout, pages: &SidebarPages) -> f32 {
    let geometry = sidebar_geometry_for(layout, pages);
    let bottom = geometry
        .items
        .iter()
        .map(|item| item.bottom)
        .fold(0.0_f32, f32::max)
        + SPACE_3;
    (bottom - layout.height).max(0.0)
}

/// Returns the sidebar page under a point at the current scroll offset.
pub fn sidebar_hit_scrolled(layout: &ShellLayout, x: f32, y: f32, scroll: f32) -> Option<Page> {
    sidebar_hit_scrolled_for(layout, x, y, scroll, &SidebarPages::all_pages())
}

/// Returns the visible sidebar page under a point at the current scroll offset.
pub fn sidebar_hit_scrolled_for(
    layout: &ShellLayout,
    x: f32,
    y: f32,
    scroll: f32,
    pages: &SidebarPages,
) -> Option<Page> {
    let list_top = layout.brand_button.bottom + SPACE_2;
    let list_bottom = layout.height;
    if !contains(layout.sidebar, x, y) || y < list_top {
        return None;
    }
    let geometry = sidebar_geometry_scrolled_for(layout, scroll, pages);
    pages
        .visible_entries()
        .find(|entry| {
            let item = geometry.items[entry.page.index()];
            width(item) > 0.0
                && height(item) > 0.0
                && item.top >= list_top
                && item.bottom <= list_bottom
                && contains(item, x, y)
        })
        .map(|entry| entry.page)
}

/// Returns the sidebar page under a point at zero scroll.
pub fn sidebar_hit(layout: &ShellLayout, x: f32, y: f32) -> Option<Page> {
    sidebar_hit_scrolled(layout, x, y, 0.0)
}

pub fn brand_hit(layout: &ShellLayout, x: f32, y: f32) -> bool {
    contains(layout.brand_button, x, y)
}

pub fn search_button_hit(layout: &ShellLayout, x: f32, y: f32) -> bool {
    contains(layout.search_button, x, y)
}

pub fn search_palette_hit(layout: &ShellLayout, x: f32, y: f32) -> bool {
    contains(layout.search_palette, x, y)
}

/// Close control inside the search field.
pub fn search_close_bounds(layout: &ShellLayout) -> D2D_RECT_F {
    let field = search_field_bounds(layout);
    let size = 24.0_f32.min(height(field)).min(width(field));
    let top = field.top + (height(field) - size) / 2.0;
    let right = (field.right - SPACE_2).max(field.left);
    let left = (right - size).max(field.left);
    rect(left, top, right, top + size)
}

/// Whether a pointer lands on the search overlay's close control.
pub fn search_close_hit(layout: &ShellLayout, x: f32, y: f32) -> bool {
    contains(search_close_bounds(layout), x, y)
}

/// Number of result rows that fit inside the palette without clipping.
pub fn search_result_capacity(layout: &ShellLayout) -> usize {
    let mut count = 0usize;
    while count < 64 && search_result_bounds(layout, count).is_some() {
        count += 1;
    }
    count
}

/// Visible row slot under a point, before applying the scroll window.
pub fn search_row_slot_at(layout: &ShellLayout, x: f32, y: f32) -> Option<usize> {
    let capacity = search_result_capacity(layout);
    (0..capacity).find(|slot| {
        search_result_bounds(layout, *slot).map_or(false, |bounds| contains(bounds, x, y))
    })
}

/// Height of the search input row inside the palette.
pub const SEARCH_FIELD_HEIGHT: f32 = 36.0;
/// Height of one search result row.
pub const SEARCH_RESULT_HEIGHT: f32 = 36.0;

pub fn search_field_bounds(layout: &ShellLayout) -> D2D_RECT_F {
    let palette = layout.search_palette;
    let left = palette.left + SPACE_4;
    let right = (palette.right - SPACE_4).max(left);
    let top = palette.top + SPACE_4;
    let bottom = (top + SEARCH_FIELD_HEIGHT).min(palette.bottom);
    rect(left, top, right, bottom)
}

/// Row bounds for a search result, or `None` when it is below the palette.
pub fn search_result_bounds(layout: &ShellLayout, index: usize) -> Option<D2D_RECT_F> {
    let palette = layout.search_palette;
    let field = search_field_bounds(layout);
    let top = field.bottom + SPACE_2 + index as f32 * (SEARCH_RESULT_HEIGHT + SPACE_1);
    let bottom = top + SEARCH_RESULT_HEIGHT;
    if top >= bottom || bottom > palette.bottom - SPACE_6 {
        return None;
    }
    Some(rect(
        palette.left + SPACE_3,
        top,
        (palette.right - SPACE_3).max(palette.left + SPACE_3),
        bottom,
    ))
}

/// Scroll position and content metrics for one page's scroll container.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollContainer {
    pub offset: f32,
    pub content_height: f32,
    pub viewport_height: f32,
}

/// Wheel step per notch in DIPs.
pub const WHEEL_STEP: f32 = 48.0;

impl ScrollContainer {
    pub fn new(viewport_height: f32) -> Self {
        Self {
            offset: 0.0,
            content_height: 0.0,
            viewport_height: if viewport_height.is_finite() {
                viewport_height.max(0.0)
            } else {
                0.0
            },
        }
    }

    pub fn max_offset(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    pub fn set_viewport_height(&mut self, viewport_height: f32) {
        self.viewport_height = if viewport_height.is_finite() {
            viewport_height.max(0.0)
        } else {
            0.0
        };
        self.clamp();
    }

    pub fn set_content_height(&mut self, content_height: f32) {
        self.content_height = if content_height.is_finite() {
            content_height.max(0.0)
        } else {
            0.0
        };
        self.clamp();
    }

    pub fn set_offset(&mut self, offset: f32) {
        self.offset = if offset.is_finite() { offset } else { 0.0 };
        self.clamp();
    }

    pub fn scroll_by(&mut self, delta: f32) {
        if delta.is_finite() {
            self.offset += delta;
        }
        self.clamp();
    }

    /// Positive wheel notches scroll down.
    pub fn scroll_wheel(&mut self, notches: f32) {
        if notches.is_finite() {
            self.scroll_by(notches * WHEEL_STEP);
        }
    }

    pub fn clamp(&mut self) {
        self.offset =
            widgets::clamp_scroll_offset(self.offset, self.content_height, self.viewport_height);
    }

    /// Scrolls the smallest amount that brings an item fully into view.
    pub fn ensure_visible(&mut self, item_top: f32, item_height: f32) -> f32 {
        if !item_top.is_finite() || !item_height.is_finite() {
            return self.offset;
        }
        let max = self.max_offset();
        let bottom = item_top + item_height.max(0.0);
        if item_top < self.offset {
            self.offset = item_top;
        } else if bottom > self.offset + self.viewport_height {
            self.offset = bottom - self.viewport_height;
        }
        self.offset = self.offset.clamp(0.0, max);
        self.offset
    }

    pub fn scrollbar(&self, track: D2D_RECT_F) -> Option<ScrollbarGeometry> {
        widgets::scrollbar_geometry(
            track,
            self.content_height,
            self.viewport_height,
            self.offset,
        )
    }

    pub fn scrollbar_drag_offset(&self, track: D2D_RECT_F, y: f32) -> f32 {
        widgets::scrollbar_offset_at(track, self.content_height, self.viewport_height, y)
    }
}

/// Visual state the shell needs while painting one frame.
pub struct ShellFrame<'a> {
    pub page: Page,
    /// Visible sidebar routes and its dynamic discrete adapter label.
    pub sidebar_pages: &'a SidebarPages,
    pub search_open: bool,
    pub search_query: &'a str,
    pub hovered_page: Option<Page>,
    pub focused_page: Option<Page>,
    pub brand_hovered: bool,
    pub brand_focused: bool,
    pub search_hovered: bool,
    pub search_focused: bool,
    pub scrollbar_hovered: bool,
    pub scroll: ScrollContainer,
    pub search_results: &'a [search::SearchItem],
    pub search_selection: usize,
    pub hovered_result: Option<usize>,
    pub search_field_focused: bool,
    pub search_close_focused: bool,
    pub search_close_hovered: bool,
    pub sidebar_active: Option<f32>,
    pub brand_feedback: f32,
    pub search_selection_alpha: f32,
    pub sidebar_scroll: f32,
}

impl<'a> ShellFrame<'a> {
    pub fn for_page(page: Page, scroll: ScrollContainer, sidebar_pages: &'a SidebarPages) -> Self {
        Self {
            page,
            sidebar_pages,
            search_open: false,
            search_query: "",
            hovered_page: None,
            focused_page: None,
            brand_hovered: false,
            brand_focused: false,
            search_hovered: false,
            search_focused: false,
            scrollbar_hovered: false,
            scroll,
            search_results: &[],
            search_selection: 0,
            hovered_result: None,
            search_field_focused: false,
            search_close_focused: false,
            search_close_hovered: false,
            sidebar_active: None,
            brand_feedback: 1.0,
            search_selection_alpha: 1.0,
            sidebar_scroll: 0.0,
        }
    }
}

/// Paints the background, sidebar and topbar. Page content and overlays are
/// painted by their own functions on top of this frame.
pub fn paint_shell(canvas: &Canvas, layout: &ShellLayout, frame: &ShellFrame) -> Result<()> {
    let window = rect(0.0, 0.0, layout.width, layout.height);
    canvas.fill_rect(window, brush_ref(&canvas.brushes.bg));
    paint_sidebar(canvas, layout, frame)?;
    paint_topbar(canvas, layout, frame)
}

fn paint_clipped(
    canvas: &Canvas,
    bounds: D2D_RECT_F,
    draw: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return Ok(());
    }
    unsafe {
        canvas
            .target
            .PushAxisAlignedClip(&bounds, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let result = draw();
    unsafe {
        canvas.target.PopAxisAlignedClip();
    }
    result
}

fn sidebar_label_alpha(expansion: f32) -> f32 {
    let expansion = if expansion.is_finite() {
        expansion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Labels fade across the last 45% of the 200 ms Standard width
    // transition (about 90 ms, matching the Fast token).
    ((expansion - 0.55) / 0.45).clamp(0.0, 1.0)
}

fn paint_sidebar(canvas: &Canvas, layout: &ShellLayout, frame: &ShellFrame) -> Result<()> {
    if width(layout.sidebar) <= 0.0 || height(layout.sidebar) <= 0.0 {
        return Ok(());
    }
    paint_clipped(canvas, layout.sidebar, || {
        canvas.fill_rect(layout.sidebar, brush_ref(&canvas.brushes.sidebar));
        if layout.sidebar.right < layout.width {
            let divider = rect(
                layout.sidebar.right - 1.0,
                layout.sidebar.top,
                layout.sidebar.right,
                layout.sidebar.bottom,
            );
            canvas.fill_rect(divider, brush_ref(&canvas.brushes.border));
        }

        let geometry =
            sidebar_geometry_scrolled_for(layout, frame.sidebar_scroll, frame.sidebar_pages);
        let list_top = layout.brand_button.bottom + SPACE_2;
        let list_bottom = layout.height;
        let label_alpha = sidebar_label_alpha(layout.sidebar_expansion);
        let expansion = if layout.sidebar_expansion.is_finite() {
            layout.sidebar_expansion.clamp(0.0, 1.0)
        } else {
            0.0
        };
        paint_brand(canvas, layout, frame, label_alpha)?;
        let visible_count = frame.sidebar_pages.visible_count();
        let fallback_pos = frame.sidebar_pages.visible_index(frame.page).unwrap_or(0) as f32;
        let active_pos = frame.sidebar_active.unwrap_or(fallback_pos);
        let active_pos = if active_pos.is_finite() && visible_count > 0 {
            active_pos.clamp(0.0, (visible_count - 1) as f32)
        } else {
            0.0
        };
        let active_low = active_pos.floor() as usize;
        let active_high = (active_low + 1).min(visible_count.saturating_sub(1));
        let active_rect = match (
            frame.sidebar_pages.visible_at(active_low),
            frame.sidebar_pages.visible_at(active_high),
        ) {
            (Some(low), Some(high)) => mix_rect(
                geometry.items[low.page.index()],
                geometry.items[high.page.index()],
                active_pos - active_low as f32,
            ),
            _ => rect(0.0, 0.0, 0.0, 0.0),
        };
        let active_bar = rect(
            active_rect.left,
            active_rect.top + SPACE_2,
            active_rect.left + 3.0,
            active_rect.bottom - SPACE_2,
        );
        if active_rect.top >= list_top && active_rect.bottom <= list_bottom {
            canvas.fill_round(
                active_rect,
                RADIUS_CONTROL,
                brush_ref(&canvas.brushes.sidebar_active),
            );
            canvas.fill_round(active_bar, 1.5, brush_ref(&canvas.brushes.accent));
        }

        if label_alpha > 0.001 {
            for (index, group) in PageGroup::ALL.iter().enumerate() {
                let header = geometry.headers[index];
                if header.top >= list_top
                    && header.bottom <= list_bottom
                    && width(header) > 0.0
                    && height(header) > 0.0
                {
                    canvas.text_alpha(
                        group.label(),
                        header,
                        TYPE_MICRO,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        TextAlign::Leading,
                        false,
                        brush_ref(&canvas.brushes.muted),
                        label_alpha,
                    )?;
                }
            }
        }

        for entry in frame.sidebar_pages.visible_entries() {
            let bounds = geometry.items[entry.page.index()];
            if bounds.top < list_top
                || bounds.bottom > list_bottom
                || width(bounds) <= 0.0
                || height(bounds) <= 0.0
            {
                continue;
            }
            let selected = entry.page == frame.page;
            let hovered = frame.hovered_page == Some(entry.page);
            let focused = frame.focused_page == Some(entry.page);
            if hovered && !selected {
                canvas.fill_round(
                    bounds,
                    RADIUS_CONTROL,
                    brush_ref(&canvas.brushes.card_hover),
                );
            }
            if focused {
                canvas.focus_ring(bounds, RADIUS_CONTROL);
            }
            let label_brush = if selected {
                brush_ref(&canvas.brushes.ink)
            } else {
                brush_ref(&canvas.brushes.muted)
            };
            let icon_brush = if selected {
                brush_ref(&canvas.brushes.accent)
            } else if hovered || focused {
                brush_ref(&canvas.brushes.ink)
            } else {
                brush_ref(&canvas.brushes.muted)
            };
            let icon_size = 18.0_f32.min(height(bounds));
            let icon_left = bounds.left + 9.0 + 3.0 * expansion;
            let icon_bounds = rect(
                icon_left,
                bounds.top + (height(bounds) - icon_size) / 2.0,
                icon_left + icon_size,
                bounds.top + (height(bounds) + icon_size) / 2.0,
            );
            draw_icon(
                canvas,
                icons::for_page(entry.page),
                icon_bounds,
                icon_brush,
                1.8,
            );
            if label_alpha > 0.001 {
                let label_left = icon_bounds.right + SPACE_2;
                let label_bounds = rect(
                    label_left,
                    bounds.top,
                    bounds.right - SPACE_2,
                    bounds.bottom,
                );
                if width(label_bounds) > 4.0 {
                    let label =
                        fitted_sidebar_label(frame.sidebar_pages, entry.page, width(label_bounds));
                    canvas.text_alpha(
                        &label,
                        label_bounds,
                        TYPE_BODY,
                        if selected {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        TextAlign::Leading,
                        true,
                        label_brush,
                        label_alpha,
                    )?;
                }
            }
        }
        Ok(())
    })
}

fn paint_brand(
    canvas: &Canvas,
    layout: &ShellLayout,
    frame: &ShellFrame,
    label_alpha: f32,
) -> Result<()> {
    let bounds = layout.brand_button;
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return Ok(());
    }
    let feedback = widgets::clamp01(frame.brand_feedback);
    let feedback_bounds = expand(bounds, 3.0);
    let _ = crate::host::paint_with_alpha(canvas.target, feedback_bounds, feedback, || {
        if frame.brand_hovered || frame.brand_focused {
            canvas.fill_round(
                bounds,
                RADIUS_CONTROL,
                brush_ref(&canvas.brushes.card_hover),
            );
        }
        if frame.brand_focused {
            canvas.focus_ring(bounds, RADIUS_CONTROL);
        }
        Ok(())
    });
    let mark_size = 28.0_f32.min(width(bounds)).min(height(bounds));
    let expansion = if layout.sidebar_expansion.is_finite() {
        layout.sidebar_expansion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let centered = bounds.left + (width(bounds) - mark_size) / 2.0;
    let leading = bounds.left + SPACE_2;
    let mark_left = centered + (leading - centered) * expansion;
    let mark = rect(
        mark_left,
        bounds.top + (height(bounds) - mark_size) / 2.0,
        mark_left + mark_size,
        bounds.top + (height(bounds) + mark_size) / 2.0,
    );
    canvas.fill_round(mark, RADIUS_CHIP, brush_ref(&canvas.brushes.accent));
    draw_icon(
        canvas,
        Icon::Brand,
        inset(mark, 6.0, 6.0),
        brush_ref(&canvas.brushes.on_accent),
        2.2,
    );
    if label_alpha > 0.001 {
        let text_left = mark.right + SPACE_2;
        if text_left < bounds.right - SPACE_1 {
            let middle = bounds.top + height(bounds) / 2.0;
            let line_bounds =
                |top: f32, bottom: f32| rect(text_left, top, bounds.right - SPACE_1, bottom);
            canvas.text_alpha(
                "Norlith",
                line_bounds(bounds.top, middle),
                TYPE_BODY,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.ink),
                label_alpha,
            )?;
            canvas.text_alpha(
                "Cleaner",
                line_bounds(middle, bounds.bottom),
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
                label_alpha,
            )?;
        }
    }
    Ok(())
}

/// Short section label shown in the topbar so page titles are not repeated in
/// both the topbar and the page heading.
pub fn topbar_label(page: Page) -> &'static str {
    page_entry(page).group.label()
}

fn paint_topbar(canvas: &Canvas, layout: &ShellLayout, frame: &ShellFrame) -> Result<()> {
    if width(layout.topbar) <= 0.0 || height(layout.topbar) <= 0.0 {
        return Ok(());
    }
    canvas.fill_rect(layout.topbar, brush_ref(&canvas.brushes.bg));
    let underline = rect(
        layout.topbar.left,
        (layout.topbar.bottom - 1.0).max(layout.topbar.top),
        layout.topbar.right,
        layout.topbar.bottom,
    );
    canvas.fill_rect(underline, brush_ref(&canvas.brushes.border));

    let title_right = (layout.search_button.left - SPACE_4).max(layout.topbar.left);
    let title_bounds = rect(
        layout.topbar.left + SPACE_5,
        layout.topbar.top,
        title_right,
        layout.topbar.bottom,
    );
    canvas.text(
        topbar_label(frame.page),
        title_bounds,
        TYPE_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.accent),
    )?;

    let search = layout.search_button;
    if width(search) > 0.0 && height(search) > 0.0 {
        if frame.search_hovered || frame.search_open {
            canvas.fill_round(
                search,
                RADIUS_CONTROL,
                brush_ref(&canvas.brushes.card_hover),
            );
        }
        if frame.search_focused {
            canvas.focus_ring(search, RADIUS_CONTROL);
        }
        let icon_size = 18.0_f32.min(width(search).min(height(search)));
        let icon_bounds = rect(
            search.left + (width(search) - icon_size) / 2.0,
            search.top + (height(search) - icon_size) / 2.0,
            search.left + (width(search) + icon_size) / 2.0,
            search.top + (height(search) + icon_size) / 2.0,
        );
        draw_icon(
            canvas,
            Icon::Search,
            icon_bounds,
            brush_ref(&canvas.brushes.ink),
            1.9,
        );
    }
    Ok(())
}

/// Paints the scrollbar thumb for the active page when its content overflows.
pub fn paint_scrollbar(canvas: &Canvas, layout: &ShellLayout, frame: &ShellFrame) {
    let _ = canvas.scrollbar(
        layout.scrollbar_track,
        frame.scroll.content_height,
        frame.scroll.viewport_height,
        frame.scroll.offset,
        frame.scrollbar_hovered,
    );
}

/// Paints the transient status toast above page content and below overlays.
pub fn paint_toast(canvas: &Canvas, layout: &ShellLayout, text: &str, progress: f32) {
    if text.is_empty() || width(layout.content) <= 0.0 || height(layout.content) <= 0.0 {
        return;
    }
    let progress = widgets::clamp01(progress);
    let content = layout.content;
    let max_width = (width(content) - SPACE_6 * 2.0).max(0.0).min(560.0);
    if max_width <= 0.0 {
        return;
    }
    let text_scale = charts::text_scale_factor();
    let estimated =
        text.chars().count() as f32 * (TYPE_SMALL * 0.58 * text_scale) + SPACE_4 * 2.0;
    let toast_width = estimated.clamp(max_width.min(120.0), max_width);
    let toast_height = 34.0_f32.min(height(content));
    let left = content.left + (width(content) - toast_width) / 2.0;
    let rise = (1.0 - progress) * 8.0;
    let bottom = (layout.height - SPACE_4).max(content.top + toast_height);
    let max_top = (layout.height - toast_height).max(content.top);
    let top = (bottom - toast_height + rise).clamp(content.top, max_top);
    let bounds = rect(left, top, left + toast_width, top + toast_height);
    canvas.fill_round(bounds, RADIUS_CHIP, brush_ref(&canvas.brushes.toast_bg));
    canvas.stroke_round(bounds, RADIUS_CHIP, brush_ref(&canvas.brushes.border), 1.0);
    let inner = inset(bounds, SPACE_3, 0.0);
    let fitted = crate::ui::charts::fit_text(text, width(inner), TYPE_SMALL);
    let _ = canvas.text(
        &fitted,
        inner,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.toast_ink),
    );
}

/// Paints the search overlay above page content once its frame is visible.
pub fn paint_search_overlay(
    canvas: &Canvas,
    layout: &ShellLayout,
    frame: &ShellFrame,
    progress: f32,
) -> Result<()> {
    if !frame.search_open {
        return Ok(());
    }
    let veiled = rect(0.0, 0.0, layout.width, layout.height);
    canvas.fill_rect(veiled, brush_ref(&canvas.brushes.veil));
    let base = layout.search_palette;
    if width(base) <= 0.0 || height(base) <= 0.0 {
        return Ok(());
    }
    let progress = widgets::clamp01(progress);
    let scale = 0.94 + 0.06 * progress;
    let rise = (1.0 - progress) * 10.0;
    let palette_width = width(base) * scale;
    let palette_height = height(base) * scale;
    let palette_left = base.left + (width(base) - palette_width) / 2.0;
    let palette_top = base.top + (height(base) - palette_height) / 2.0 + rise;
    let visual = ShellLayout {
        search_palette: rect(
            palette_left,
            palette_top,
            palette_left + palette_width,
            palette_top + palette_height,
        ),
        ..*layout
    };
    let palette = visual.search_palette;
    canvas.fill_round(palette, RADIUS_DIALOG, brush_ref(&canvas.brushes.card));
    canvas.stroke_round(
        palette,
        RADIUS_DIALOG,
        brush_ref(&canvas.brushes.border),
        1.0,
    );

    let field = search_field_bounds(&visual);
    canvas.fill_round(field, RADIUS_CONTROL, brush_ref(&canvas.brushes.card_alt));
    canvas.stroke_round(
        field,
        RADIUS_CONTROL,
        brush_ref(&canvas.brushes.border_strong),
        1.0,
    );
    if frame.search_field_focused {
        canvas.focus_ring(field, RADIUS_CONTROL);
    }
    let close = search_close_bounds(&visual);
    let text_right = (close.left - SPACE_2).max(field.left + SPACE_3);
    let text_bounds = rect(field.left + SPACE_3, field.top, text_right, field.bottom);
    let empty = frame.search_query.is_empty();
    let label = if empty {
        "Search pages and actions"
    } else {
        frame.search_query
    };
    let label_brush = if empty {
        brush_ref(&canvas.brushes.muted)
    } else {
        brush_ref(&canvas.brushes.ink)
    };
    canvas.text(
        label,
        text_bounds,
        TYPE_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        label_brush,
    )?;

    if width(close) > 0.0 && height(close) > 0.0 {
        if frame.search_close_hovered {
            canvas.fill_round(close, RADIUS_CHIP, brush_ref(&canvas.brushes.card_hover));
        }
        if frame.search_close_focused {
            canvas.focus_ring(close, RADIUS_CHIP);
        }
        let icon = brush_ref(&canvas.brushes.muted);
        let mark = inset(close, 7.0, 7.0);
        canvas.line(mark.left, mark.top, mark.right, mark.bottom, 1.6, icon);
        canvas.line(mark.right, mark.top, mark.left, mark.bottom, 1.6, icon);
    }

    let capacity = search_result_capacity(&visual);
    let total = frame.search_results.len();
    if total == 0 {
        let top = field.bottom + SPACE_3;
        let bottom = (top + 24.0).min(palette.bottom - SPACE_3);
        if bottom > top {
            let message = if frame.search_query.trim().is_empty() {
                "No pages or actions available."
            } else {
                "No results match this search."
            };
            canvas.text_small(
                message,
                rect(field.left, top, field.right, bottom),
                brush_ref(&canvas.brushes.muted),
            );
        }
    } else {
        let selection = frame.search_selection.min(total - 1);
        let (start, visible) = search::visible_result_range(total, selection, capacity);
        for slot in 0..visible {
            let index = start + slot;
            let Some(item) = frame.search_results.get(index) else {
                continue;
            };
            let Some(bounds) = search_result_bounds(&visual, slot) else {
                continue;
            };
            let selected = index == selection;
            let hovered = frame.hovered_result == Some(index);
            if selected {
                let selection_alpha = widgets::clamp01(frame.search_selection_alpha);
                if selection_alpha > 0.0 {
                    let _ = crate::host::paint_with_alpha(
                        canvas.target,
                        expand(bounds, 4.0),
                        selection_alpha,
                        || {
                            canvas.fill_round(
                                bounds,
                                RADIUS_CONTROL,
                                brush_ref(&canvas.brushes.accent_soft),
                            );
                            if frame.search_field_focused {
                                canvas.focus_ring(bounds, RADIUS_CONTROL);
                            }
                            Ok(())
                        },
                    );
                }
            } else if hovered {
                canvas.fill_round(
                    bounds,
                    RADIUS_CONTROL,
                    brush_ref(&canvas.brushes.card_hover),
                );
            }
            let group_width = (width(bounds) * 0.3).clamp(48.0, 120.0);
            let title_right = (bounds.right - group_width - SPACE_2).max(bounds.left + SPACE_2);
            canvas.text(
                search::display_title(item, frame.sidebar_pages),
                rect(
                    bounds.left + SPACE_3,
                    bounds.top,
                    title_right,
                    bounds.bottom,
                ),
                TYPE_BODY,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.ink),
            )?;
            let group_left = (bounds.right - group_width - SPACE_2).max(bounds.left);
            let group_bounds = rect(
                group_left,
                bounds.top,
                (bounds.right - SPACE_3).max(group_left),
                bounds.bottom,
            );
            if width(group_bounds) > 0.0 {
                canvas.text(
                    item.group,
                    group_bounds,
                    TYPE_CAPTION,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Trailing,
                    true,
                    brush_ref(&canvas.brushes.muted),
                )?;
            }
        }
    }

    let hint_bottom = palette.bottom - SPACE_2;
    let hint_top = (hint_bottom - 16.0).max(field.bottom + SPACE_2);
    if hint_bottom > hint_top {
        canvas.text_micro(
            "Type to filter. Up and Down move, Enter opens, Esc closes.",
            rect(field.left, hint_top, field.right, hint_bottom),
            brush_ref(&canvas.brushes.muted),
        );
    }
    Ok(())
}

/// Paints the shared modal dialog above everything else.
pub fn paint_dialog_overlay(
    canvas: &Canvas,
    layout: &ShellLayout,
    dialog: &dialogs::Dialog,
    focused: Option<FocusId>,
    hovered: Option<dialogs::DialogHit>,
    motion: Option<(&crate::ui::motion::MotionState, u64)>,
) -> Result<()> {
    let measured = dialog_layout(layout, dialog);
    dialogs::paint(
        canvas,
        window_bounds(layout),
        &measured,
        dialog,
        focused,
        hovered,
        motion,
    )
}

/// Full client rectangle in DIPs for modal layout.
pub fn window_bounds(layout: &ShellLayout) -> D2D_RECT_F {
    rect(0.0, 0.0, layout.width, layout.height)
}

/// Measures a modal inside the current client bounds.
pub fn dialog_layout(layout: &ShellLayout, dialog: &dialogs::Dialog) -> dialogs::DialogLayout {
    dialogs::layout(window_bounds(layout), dialog)
}

/// Shared fallback body for pages whose dedicated module has not landed yet.
pub fn paint_placeholder_page(canvas: &Canvas, layout: &ShellLayout, page: Page) {
    let viewport = content_viewport(layout);
    if width(viewport) <= 0.0 || height(viewport) <= 0.0 {
        return;
    }
    let heading = rect(
        viewport.left,
        viewport.top,
        (viewport.right - SPACE_4).max(viewport.left),
        viewport.top + 36.0,
    );
    canvas.text_display(page.title(), heading, brush_ref(&canvas.brushes.ink));
    let subtitle = rect(
        viewport.left,
        heading.bottom + SPACE_1,
        (viewport.right - SPACE_4).max(viewport.left),
        (heading.bottom + SPACE_1 + 36.0).min(viewport.bottom),
    );
    if height(subtitle) > 0.0 {
        canvas.text_small(page.subtitle(), subtitle, brush_ref(&canvas.brushes.muted));
    }
    let card_top = subtitle.bottom + SPACE_4;
    let card_bottom = (card_top + 132.0).min(viewport.bottom);
    if card_bottom <= card_top + 24.0 {
        return;
    }
    let card = rect(
        viewport.left,
        card_top,
        (viewport.right - SPACE_4).max(viewport.left),
        card_bottom,
    );
    canvas.card(card);
    let inner = inset(card, SPACE_5, SPACE_5);
    if height(inner) > 44.0 && width(inner) > 0.0 {
        canvas.section_header(
            rect(inner.left, inner.top, inner.right, inner.top + 24.0),
            "Not built yet",
            None,
        );
        canvas.text_small(
            "This page's live view is not built yet. Its route and shared shell are in place.",
            rect(inner.left, inner.top + 32.0, inner.right, inner.top + 82.0),
            brush_ref(&canvas.brushes.muted),
        );
    }
}

/// Scrollable extent below the placeholder viewport.
pub const PLACEHOLDER_SCROLL_EXTENT: f32 = 320.0;

/// Content height of a placeholder page, always taller than its viewport.
pub fn placeholder_content_height(layout: &ShellLayout) -> f32 {
    height(content_viewport(layout)) + PLACEHOLDER_SCROLL_EXTENT
}

/// Placeholder page body shifted by the active scroll container offset.
pub fn paint_placeholder_page_scrolled(
    canvas: &Canvas,
    layout: &ShellLayout,
    page: Page,
    scroll_offset: f32,
) {
    let viewport = content_viewport(layout);
    if width(viewport) <= 0.0 || height(viewport) <= 0.0 {
        return;
    }
    let content_height = placeholder_content_height(layout);
    let offset = widgets::clamp_scroll_offset(scroll_offset, content_height, height(viewport));
    let right = (viewport.right - SPACE_4).max(viewport.left);
    let visible = |top: f32, tall: f32| -> Option<D2D_RECT_F> {
        let top = viewport.top + top - offset;
        let bottom = top + tall;
        if bottom <= viewport.top || top >= viewport.bottom {
            return None;
        }
        Some(rect(
            viewport.left,
            top.max(viewport.top),
            right,
            bottom.min(viewport.bottom),
        ))
    };

    if let Some(bounds) = visible(0.0, 36.0) {
        canvas.text_display(page.title(), bounds, brush_ref(&canvas.brushes.ink));
    }
    if let Some(bounds) = visible(36.0 + SPACE_1, 36.0) {
        canvas.text_small(page.subtitle(), bounds, brush_ref(&canvas.brushes.muted));
    }
    let card_top = 36.0 + SPACE_1 + 36.0 + SPACE_4;
    if let Some(bounds) = visible(card_top, 132.0) {
        canvas.card(bounds);
        let inner = inset(bounds, SPACE_5, SPACE_5);
        if height(inner) > 44.0 && width(inner) > 0.0 {
            canvas.section_header(
                rect(inner.left, inner.top, inner.right, inner.top + 24.0),
                "Not built yet",
                None,
            );
            canvas.text_small(
                "This page's live view is not built yet. Its route and shared shell are in place.",
                rect(inner.left, inner.top + 32.0, inner.right, inner.top + 82.0),
                brush_ref(&canvas.brushes.muted),
            );
        }
    }

    let mut row_top = card_top + 132.0 + SPACE_4;
    let mut index = 1usize;
    while row_top + 80.0 <= content_height - SPACE_5 {
        if let Some(bounds) = visible(row_top, 80.0) {
            canvas.card(bounds);
            let inner = inset(bounds, SPACE_5, SPACE_3);
            if width(inner) > 0.0 && height(inner) > 20.0 {
                canvas.section_header(
                    rect(inner.left, inner.top, inner.right, inner.top + 24.0),
                    &format!("Section {index}"),
                    None,
                );
                canvas.text_small(
                    "Not built yet.",
                    rect(inner.left, inner.top + 28.0, inner.right, inner.top + 52.0),
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
        row_top += 80.0 + SPACE_3;
        index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_covers_every_page_in_discriminant_order() {
        assert_eq!(PAGE_REGISTRY.len(), PAGE_COUNT);
        for (index, entry) in PAGE_REGISTRY.iter().enumerate() {
            assert_eq!(entry.page.index(), index);
            assert_eq!(entry.page, Page::ALL[index]);
            assert_eq!(entry.page.title(), entry.label);
            assert_eq!(page_entry(entry.page).label, entry.label);
        }
        let monitor = PAGE_REGISTRY
            .iter()
            .filter(|entry| entry.group == PageGroup::Monitor)
            .count();
        let maintain = PAGE_REGISTRY
            .iter()
            .filter(|entry| entry.group == PageGroup::Maintain)
            .count();
        let app = PAGE_REGISTRY
            .iter()
            .filter(|entry| entry.group == PageGroup::App)
            .count();
        assert_eq!((monitor, maintain, app), (10, 3, 2));
    }

    #[test]
    fn routes_keep_the_three_legacy_pages_and_placeholder_for_the_rest() {
        for page in Page::ALL {
            match page {
                Page::Overview | Page::Cleanup | Page::Settings | Page::About => {
                    assert_eq!(page_route(page), PageRoute::Legacy)
                }
                _ => assert_eq!(page_route(page), PageRoute::Placeholder),
            }
        }
    }

    #[test]
    fn shell_layout_moves_between_expanded_and_collapsed_sidebar() {
        let expanded = shell_layout(760.0, 620.0, false);
        let collapsed = shell_layout(760.0, 620.0, true);
        assert_eq!(width(expanded.sidebar), SIDEBAR_EXPANDED);
        assert_eq!(width(collapsed.sidebar), SIDEBAR_COLLAPSED);
        assert_eq!(height(expanded.topbar), TOPBAR_HEIGHT);
        assert_eq!(expanded.content.left, expanded.sidebar.right);
        assert_eq!(expanded.content.top, expanded.topbar.bottom);
        assert!(contains(expanded.sidebar, 0.0, 0.0));
        assert!(contains(expanded.search_button, 730.0, 28.0));
        assert!(contains(
            expanded.search_palette,
            expanded.width / 2.0,
            80.0
        ));
        assert!(contains(
            expanded.brand_button,
            expanded.brand_button.left + 1.0,
            20.0
        ));
    }

    #[test]
    fn shell_layout_fits_small_and_invalid_sizes_without_overflow() {
        let tiny = shell_layout(40.0, 30.0, false);
        assert!(width(tiny.sidebar) <= 40.0);
        assert!(tiny.search_palette.right <= tiny.width + 0.001);
        assert!(tiny.search_palette.bottom <= tiny.height + 0.001);
        assert!(tiny.brand_button.right <= tiny.width + 0.001);
        let none = shell_layout(f32::NAN, f32::NAN, true);
        assert_eq!(none.width, 0.0);
        assert_eq!(none.height, 0.0);
    }

    #[test]
    fn topbar_labels_show_sections_without_repeating_page_titles() {
        for entry in PAGE_REGISTRY.iter() {
            let label = topbar_label(entry.page);
            assert_eq!(label, entry.group.label());
            assert_ne!(label, entry.page.title());
        }
        assert_eq!(topbar_label(Page::Overview), "Monitor");
        assert_eq!(topbar_label(Page::Settings), "App");
    }

    #[test]
    fn sidebar_rows_stay_inside_the_sidebar_and_do_not_overlap() {
        for (surface_width, surface_height) in [
            (MIN_CLIENT_WIDTH_DIP, MIN_CLIENT_HEIGHT_DIP),
            (760.0, 620.0),
        ] {
            for collapsed in [false, true] {
                let layout = shell_layout(surface_width, surface_height, collapsed);
                let geometry = sidebar_geometry(&layout);
                let mut previous_bottom = geometry.brand.bottom;
                for entry in PAGE_REGISTRY.iter() {
                    let item = geometry.items[entry.page.index()];
                    assert!(item.left >= layout.sidebar.left);
                    assert!(item.right <= layout.sidebar.right);
                    assert!(item.top >= previous_bottom);
                    previous_bottom = item.bottom;
                }
                let max_scroll = sidebar_max_scroll(&layout);
                assert!(previous_bottom <= layout.height + max_scroll + 0.01);
                let scrolled = sidebar_geometry_scrolled(&layout, max_scroll);
                let last = scrolled.items[Page::About.index()];
                assert!(last.top >= layout.brand_button.bottom + SPACE_2);
                assert!(last.bottom <= layout.height + 0.01);
                let first = geometry.items[0];
                assert_eq!(
                    sidebar_hit(&layout, first.left + 4.0, first.top + 4.0),
                    Some(Page::Overview)
                );
                assert_eq!(
                    sidebar_hit_scrolled(&layout, last.left + 4.0, last.top + 4.0, max_scroll),
                    Some(Page::About)
                );
                let brand = layout.brand_button;
                assert!(brand_hit(&layout, brand.left + 1.0, brand.top + 1.0));
                assert!(!brand_hit(&layout, layout.width, layout.height));
            }
        }
    }

    #[test]
    fn hidden_discrete_page_keeps_the_sidebar_layout_and_focus_order_unchanged() {
        let hidden = SidebarPages::without_discrete_gpu();
        let all = SidebarPages::all_pages();
        assert!(!hidden.shows(Page::DiscreteGpu));
        assert!(all.shows(Page::DiscreteGpu));
        assert_eq!(hidden.label_for(Page::Npu), "NPU");
        assert_eq!(hidden.label_for(Page::DiscreteGpu), "Discrete GPU");

        for (surface_width, surface_height) in [
            (MIN_CLIENT_WIDTH_DIP, MIN_CLIENT_HEIGHT_DIP),
            (760.0, 620.0),
        ] {
            for collapsed in [false, true] {
                let layout = shell_layout(surface_width, surface_height, collapsed);
                let hidden_geometry = sidebar_geometry_for(&layout, &hidden);
                let all_geometry = sidebar_geometry_for(&layout, &all);
                let hidden_discrete = hidden_geometry.items[Page::DiscreteGpu.index()];
                assert_eq!(width(hidden_discrete), 0.0);
                assert_eq!(height(hidden_discrete), 0.0);
                assert_eq!(
                    hidden_geometry.items[Page::Gpu.index()],
                    all_geometry.items[Page::Gpu.index()]
                );
                let hidden_npu = hidden_geometry.items[Page::Npu.index()];
                let all_npu = all_geometry.items[Page::Npu.index()];
                assert!(width(hidden_npu) > 0.0 && height(hidden_npu) > 0.0);
                assert!(hidden_npu.top < all_npu.top);
                let mut previous_bottom = hidden_geometry.brand.bottom;
                for entry in hidden.visible_entries() {
                    let item = hidden_geometry.items[entry.page.index()];
                    assert!(item.top >= previous_bottom);
                    assert!(item.left >= layout.sidebar.left);
                    assert!(item.right <= layout.sidebar.right);
                    previous_bottom = item.bottom;
                }
                let hidden_scroll = sidebar_max_scroll_for(&layout, &hidden);
                let all_scroll = sidebar_max_scroll_for(&layout, &all);
                assert!(hidden_scroll < all_scroll);

                let hit = sidebar_hit_scrolled_for(
                    &layout,
                    hidden_npu.left + 4.0,
                    hidden_npu.top + 4.0,
                    0.0,
                    &hidden,
                );
                assert_eq!(hit, Some(Page::Npu));
            }
        }

        let hidden_order = shell_focus_order_for(&hidden);
        let all_order = shell_focus_order_for(&all);
        let discrete_focus = page_entry(Page::DiscreteGpu).focus;
        assert!(!hidden_order.contains(&discrete_focus));
        assert_eq!(hidden_order.len(), all_order.len() - 1);
        assert_eq!(all_order.len(), PAGE_COUNT + 2);
        assert!(all_order.contains(&discrete_focus));
        let gpu_pos = all_order
            .iter()
            .position(|focus| *focus == page_entry(Page::Gpu).focus)
            .expect("gpu focus");
        let discrete_pos = all_order
            .iter()
            .position(|focus| *focus == discrete_focus)
            .expect("discrete focus");
        let npu_pos = all_order
            .iter()
            .position(|focus| *focus == page_entry(Page::Npu).focus)
            .expect("npu focus");
        assert_eq!(discrete_pos, gpu_pos + 1);
        assert_eq!(npu_pos, discrete_pos + 1);
    }

    #[test]
    fn visible_discrete_page_uses_runtime_name_and_keeps_rows_separate() {
        let runtime_name = "Runtime Test Adapter";
        let pages = SidebarPages::from_discrete_name(Some(runtime_name));
        assert!(pages.shows(Page::DiscreteGpu));
        assert_eq!(pages.label_for(Page::DiscreteGpu), runtime_name);
        assert_eq!(
            pages.label_for(Page::Overview),
            page_entry(Page::Overview).label
        );
        assert_eq!(
            SidebarPages::from_discrete_name(Some("   ")).label_for(Page::DiscreteGpu),
            "Discrete GPU"
        );
        assert_eq!(
            SidebarPages::from_discrete_name(None).shows(Page::DiscreteGpu),
            false
        );
        assert_eq!(
            resolve_visible_page(Page::DiscreteGpu, &SidebarPages::without_discrete_gpu()),
            Page::Gpu
        );
        assert_eq!(
            resolve_visible_page(Page::DiscreteGpu, &pages),
            Page::DiscreteGpu
        );
        assert_eq!(
            icons::for_page(Page::DiscreteGpu),
            icons::for_page(Page::Gpu)
        );

        let layout = shell_layout(760.0, 620.0, false);
        let geometry = sidebar_geometry_for(&layout, &pages);
        let gpu = geometry.items[Page::Gpu.index()];
        let discrete = geometry.items[Page::DiscreteGpu.index()];
        let npu = geometry.items[Page::Npu.index()];
        assert!(width(discrete) > 0.0 && height(discrete) == 36.0);
        assert!(discrete.top >= gpu.bottom);
        assert!(npu.top >= discrete.bottom);
        assert_eq!(gpu.right, discrete.right);
        assert_eq!(
            sidebar_hit_scrolled_for(
                &layout,
                discrete.left + 4.0,
                discrete.top + 4.0,
                0.0,
                &pages,
            ),
            Some(Page::DiscreteGpu)
        );
        let focused = shell_focus_order_for(&pages);
        assert!(focused.contains(&page_entry(Page::DiscreteGpu).focus));
        let collapsed = shell_layout(760.0, 620.0, true);
        let collapsed_geometry = sidebar_geometry_for(&collapsed, &pages);
        let collapsed_item = collapsed_geometry.items[Page::DiscreteGpu.index()];
        assert!(collapsed_item.left >= collapsed.sidebar.left);
        assert!(collapsed_item.right <= collapsed.sidebar.right);

        let short = fitted_sidebar_label(&pages, Page::DiscreteGpu, 220.0);
        assert_eq!(short, runtime_name);
        let long_name =
            "A Very Long Generic Test Graphics Adapter Name That Must Fit The Sidebar Row";
        let long_pages = SidebarPages::from_discrete_name(Some(long_name));
        let fitted = fitted_sidebar_label(&long_pages, Page::DiscreteGpu, 90.0);
        assert!(!fitted.is_empty());
        assert!(fitted.ends_with('…'));
        assert!(fitted.chars().count() < long_name.chars().count());
    }

    #[test]
    fn scroll_container_clamps_wheel_and_ensures_rows_are_visible() {
        let mut scroll = ScrollContainer::new(300.0);
        scroll.set_content_height(1000.0);
        assert_eq!(scroll.max_offset(), 700.0);
        scroll.scroll_wheel(2.0);
        assert_eq!(scroll.offset, 96.0);
        scroll.scroll_by(10_000.0);
        assert_eq!(scroll.offset, 700.0);
        scroll.set_offset(-50.0);
        assert_eq!(scroll.offset, 0.0);
        assert_eq!(scroll.ensure_visible(400.0, 40.0), 140.0);
        assert_eq!(scroll.ensure_visible(20.0, 40.0), 20.0);
        scroll.set_content_height(100.0);
        assert_eq!(scroll.offset, 0.0);
        assert!(scroll.scrollbar(rect(0.0, 0.0, 8.0, 300.0)).is_none());
        scroll.set_content_height(1000.0);
        scroll.set_offset(700.0);
        let track = rect(0.0, 0.0, 8.0, 300.0);
        assert!(scroll.scrollbar(track).is_some());
        assert_eq!(scroll.scrollbar_drag_offset(track, 300.0), 700.0);
    }

    #[test]
    fn search_geometry_stays_inside_the_palette() {
        let layout = shell_layout(760.0, 620.0, false);
        let field = search_field_bounds(&layout);
        assert!(field.left >= layout.search_palette.left);
        assert!(field.right <= layout.search_palette.right);
        assert!(field.top >= layout.search_palette.top);
        assert!(field.bottom <= layout.search_palette.bottom);
        let first = search_result_bounds(&layout, 0).unwrap();
        assert!(first.top >= field.bottom);
        assert!(first.right <= layout.search_palette.right);
        let mut index = 0;
        while let Some(row) = search_result_bounds(&layout, index) {
            assert!(row.top >= field.bottom);
            assert!(row.bottom <= layout.search_palette.bottom);
            index += 1;
            assert!(index < 32);
        }
        assert!(index > 0);
        assert!(search_palette_hit(
            &layout,
            field.left + 2.0,
            field.top + 2.0
        ));
    }

    #[test]
    fn palette_for_matches_the_shared_dashboard_tokens() {
        use crate::theme::palette_for;
        use crate::ui::tokens::for_theme;
        use norlith_core::settings::AppTheme;
        use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

        fn same_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F) -> bool {
            (a.r - b.r).abs() < 1e-6
                && (a.g - b.g).abs() < 1e-6
                && (a.b - b.b).abs() < 1e-6
                && (a.a - b.a).abs() < 1e-6
        }

        for theme in [
            AppTheme::System,
            AppTheme::Light,
            AppTheme::Dark,
            AppTheme::Amoled,
        ] {
            for system_light in [true, false] {
                let palette = palette_for(theme, system_light);
                let tokens = for_theme(theme, system_light);
                let pairs = [
                    (palette.bg, tokens.bg),
                    (palette.sidebar, tokens.sidebar),
                    (palette.panel, tokens.card),
                    (palette.panel_alt, tokens.card_alt),
                    (palette.ink, tokens.ink),
                    (palette.secondary, tokens.muted),
                    (palette.accent, tokens.accent),
                    (palette.on_accent, tokens.on_accent),
                    (palette.border, tokens.border),
                    (palette.hover, tokens.card_hover),
                    (palette.track, tokens.track),
                ];
                for (actual, expected) in pairs {
                    assert!(
                        same_color(actual, expected),
                        "{theme:?} system_light={system_light} palette drifted from tokens"
                    );
                }
            }
        }
    }

    #[test]
    fn shell_focus_order_starts_with_brand_lists_every_page_and_ends_with_search() {
        let order = shell_focus_order();
        assert_eq!(order.len(), PAGE_COUNT + 2);
        assert_eq!(order.first(), Some(&FocusId::new("sidebar-brand")));
        assert_eq!(order.last(), Some(&FocusId::new("topbar-search")));
        for entry in PAGE_REGISTRY.iter() {
            assert!(order.contains(&entry.focus));
        }
        let mut unique = order.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), order.len());
        assert!(search_button_hit(
            &shell_layout(760.0, 620.0, false),
            730.0,
            28.0
        ));
    }

    #[test]
    fn search_close_and_result_rows_hit_measured_bounds() {
        let layout = shell_layout(760.0, 620.0, false);
        let field = search_field_bounds(&layout);
        let close = search_close_bounds(&layout);
        assert!(width(close) > 0.0 && height(close) > 0.0);
        assert!(contains(field, close.left, close.top));
        assert!(contains(field, close.right, close.bottom));
        assert!(search_close_hit(&layout, close.left + 1.0, close.top + 1.0));
        let capacity = search_result_capacity(&layout);
        assert!(capacity > 0);
        let first = search_result_bounds(&layout, 0).unwrap();
        assert_eq!(
            search_row_slot_at(&layout, first.left + 2.0, first.top + 2.0),
            Some(0)
        );
        assert_eq!(search_row_slot_at(&layout, field.left, field.bottom), None);
    }

    #[test]
    fn placeholder_content_scrolls_to_its_last_section() {
        let layout = shell_layout(760.0, 620.0, false);
        let viewport = content_viewport(&layout);
        let content = placeholder_content_height(&layout);
        assert!(content > height(viewport));
        let mut scroll = ScrollContainer::new(height(viewport));
        scroll.set_content_height(content);
        scroll.scroll_by(10_000.0);
        assert_eq!(scroll.offset, content - height(viewport));
        assert!(scroll.scrollbar(layout.scrollbar_track).is_some());
        let sidebar = SidebarPages::without_discrete_gpu();
        let mut frame = ShellFrame::for_page(Page::Cpu, scroll, &sidebar);
        frame.search_open = true;
        frame.search_query = "cpu";
        assert!(frame.search_results.is_empty());
        assert_eq!(frame.search_selection, 0);
    }

    #[test]
    fn dialog_helpers_center_the_modal_in_the_shell_window() {
        let layout = shell_layout(760.0, 620.0, false);
        let dialog = dialogs::Dialog::confirmation(
            "Clean now?",
            "Runs the selected operations.",
            "Clean",
            true,
        );
        let measured = dialog_layout(&layout, &dialog);
        let window = window_bounds(&layout);
        assert!(contains(window, measured.bounds.left, measured.bounds.top));
        assert!(contains(
            window,
            measured.bounds.right,
            measured.bounds.bottom
        ));
        assert_eq!(measured.hit(2.0, 2.0), dialogs::DialogHit::Outside);
        assert_eq!(
            measured.hit(
                measured.confirm_button.left + 2.0,
                measured.confirm_button.top + 2.0
            ),
            dialogs::DialogHit::Confirm
        );
    }
}
