//! Pure search index and model for the dashboard palette.
//!
//! The index is assembled from real page routes, implemented Settings rows and
//! actions that exist in `Shell`. State transitions are pure so tests can pin
//! filtering, selection, empty results and open/close behavior without a window.

use norlith_core::settings::AppTheme;

use crate::state::Page;
use crate::ui::focus::FocusId;
use crate::ui::{SidebarPages, PAGE_REGISTRY};

/// Focus ids used while the search overlay captures input.
pub const SEARCH_INPUT_ID: FocusId = FocusId::new("search-input");
pub const SEARCH_CLOSE_ID: FocusId = FocusId::new("search-close");

/// Prefix used for accessibility result-row ids.
const SEARCH_RESULT_NODE_PREFIX: &str = "search-result-";

/// Stable accessibility node id for one absolute search result index.
pub fn result_node_id(index: usize) -> String {
    format!("{SEARCH_RESULT_NODE_PREFIX}{index}")
}

/// Parses an accessibility result-row id back into its absolute index.
pub fn result_index_from_node_id(id: &str) -> Option<usize> {
    let suffix = id.strip_prefix(SEARCH_RESULT_NODE_PREFIX)?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    suffix.parse().ok()
}

/// Focus order while the palette is visible.
pub fn focus_order() -> Vec<FocusId> {
    vec![SEARCH_INPUT_ID, SEARCH_CLOSE_ID]
}

/// Settings rows that are implemented and can be reached by search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsRow {
    Theme,
    Icons,
    StartWithWindows,
    CloseToTray,
    AppUiScale,
    AppTextScale,
    ChartFill,
    ChartHeight,
    Rail,
    MusicAutohide,
    RailEdge,
    RailStyle,
    RailVariant,
    RailTheme,
    RailGradient,
    RailColors,
    RailTiming,
    RailItems,
    RailSize,
    RailTextScale,
    UpdateLatency,
    AlertClearance,
    QuietHours,
    Retention,
}

impl SettingsRow {
    pub const ALL: [SettingsRow; 24] = [
        SettingsRow::Theme,
        SettingsRow::Icons,
        SettingsRow::StartWithWindows,
        SettingsRow::CloseToTray,
        SettingsRow::AppUiScale,
        SettingsRow::AppTextScale,
        SettingsRow::ChartFill,
        SettingsRow::ChartHeight,
        SettingsRow::Rail,
        SettingsRow::MusicAutohide,
        SettingsRow::RailEdge,
        SettingsRow::RailStyle,
        SettingsRow::RailVariant,
        SettingsRow::RailTheme,
        SettingsRow::RailGradient,
        SettingsRow::RailItems,
        SettingsRow::RailSize,
        SettingsRow::RailTextScale,
        SettingsRow::UpdateLatency,
        SettingsRow::RailColors,
        SettingsRow::RailTiming,
        SettingsRow::AlertClearance,
        SettingsRow::QuietHours,
        SettingsRow::Retention,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsRow::Theme => "Theme",
            SettingsRow::Icons => "App icons",
            SettingsRow::StartWithWindows => "Start with Windows",
            SettingsRow::CloseToTray => "Close to tray",
            SettingsRow::AppUiScale => "App UI scale",
            SettingsRow::AppTextScale => "App text scale",
            SettingsRow::ChartFill => "Chart fill direction",
            SettingsRow::ChartHeight => "Chart height",
            SettingsRow::Rail => "Edge rail",
            SettingsRow::MusicAutohide => "Auto-hide music disc",
            SettingsRow::RailEdge => "Rail side",
            SettingsRow::RailStyle => "Rail usage style",
            SettingsRow::RailVariant => "Rail motion",
            SettingsRow::RailTheme => "Rail theme",
            SettingsRow::RailGradient => "Gradient rings",
            SettingsRow::RailColors => "Ring and disc colors",
            SettingsRow::RailTiming => "Rail and toast timing",
            SettingsRow::RailItems => "Rail items and order",
            SettingsRow::RailSize => "Rail size",
            SettingsRow::RailTextScale => "Rail text scale",
            SettingsRow::UpdateLatency => "Update latency",
            SettingsRow::AlertClearance => "Alert clearance margins",
            SettingsRow::QuietHours => "Quiet hours",
            SettingsRow::Retention => "Keep reading history",
        }
    }

    pub fn target_id(self) -> &'static str {
        match self {
            SettingsRow::Theme => "settings-theme",
            SettingsRow::Icons => "settings-icon-pack",
            SettingsRow::StartWithWindows => "settings-start-with-windows",
            SettingsRow::CloseToTray => "settings-close-to-tray",
            SettingsRow::AppUiScale => "settings-app-ui-scale",
            SettingsRow::AppTextScale => "settings-app-text-scale",
            SettingsRow::ChartFill => "settings-chart-fill-from-left",
            SettingsRow::ChartHeight => "settings-chart-height-minus",
            SettingsRow::Rail => "settings-rail",
            SettingsRow::MusicAutohide => "settings-rail-music-autohide",
            SettingsRow::RailEdge => "settings-rail-edge",
            SettingsRow::RailStyle => "settings-rail-style",
            SettingsRow::RailVariant => "settings-rail-variant",
            SettingsRow::RailTheme => "settings-rail-theme",
            SettingsRow::RailGradient => "settings-rail-gradient",
            SettingsRow::RailColors => "settings-rail-accent-0",
            SettingsRow::RailTiming => "settings-rail-dwell-minus",
            SettingsRow::RailItems => "settings-rail-item-toggle-0",
            SettingsRow::RailSize => "settings-rail-size",
            SettingsRow::RailTextScale => "settings-rail-text-scale",
            SettingsRow::UpdateLatency => "settings-update-latency",
            SettingsRow::AlertClearance => "settings-hysteresis-memory-minus",
            SettingsRow::QuietHours => "settings-quiet-window",
            SettingsRow::Retention => "settings-retention",
        }
    }

    pub fn keywords(self) -> &'static str {
        match self {
            SettingsRow::Theme => "theme light dark amoled system appearance colours",
            SettingsRow::Icons => "app icons icon pack lucide tabler classic style appearance",
            SettingsRow::StartWithWindows => "startup logon sign-in task automatic launch",
            SettingsRow::CloseToTray => "tray notification area close window hide",
            SettingsRow::AppUiScale => "app ui scale zoom layout interface size slider",
            SettingsRow::AppTextScale => "app text scale font size text slider",
            SettingsRow::ChartFill => {
                "chart fill direction timeline from left from right fixed scale appearance"
            }
            SettingsRow::ChartHeight => "chart height timeline size dip reset height",
            SettingsRow::Rail => "edge rail floating overlay enable show hide",
            SettingsRow::MusicAutohide => "auto hide music disc media playing spotify",
            SettingsRow::RailEdge => "rail side left right edge placement",
            SettingsRow::RailStyle => "rail style ring bar graph trend usage look",
            SettingsRow::RailVariant => "rail motion balloon slide fade glow animation",
            SettingsRow::RailTheme => {
                "rail theme preset aurora sunset ocean neon mono signal traffic rainbow prism forest ember gradient colors spectrum"
            }
            SettingsRow::RailGradient => "gradient rings circular rainbow color",
            SettingsRow::RailColors => {
                "rail ring disc color accent palette cpu gpu memory disk battery network music settings"
            }
            SettingsRow::RailTiming => {
                "rail timing delay dwell grace retract toast duration milliseconds"
            }
            SettingsRow::RailItems => {
                "rail items order visibility battery network memory cpu gpu disk scroll"
            }
            SettingsRow::RailSize => "rail scale size slider width",
            SettingsRow::RailTextScale => "rail text scale font size label slider",
            SettingsRow::UpdateLatency => "update latency refresh interval timer speed seconds",
            SettingsRow::AlertClearance => {
                "alert hysteresis clearance margin memory disk battery threshold"
            }
            SettingsRow::QuietHours => {
                "quiet hours window schedule notifications start end time"
            }
            SettingsRow::Retention => {
                "retention history keep reading data storage all year months delete prune"
            }
        }
    }
}

/// What activating a search result asks the host to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchAction {
    Navigate(Page),
    OpenSettingsRow(SettingsRow),
    SetTheme(AppTheme),
    ToggleSidebar,
    ToggleAutoStart,
    ToggleCloseToTray,
    ToggleRail,
    SetRailEdgeLeft,
    SetRailEdgeRight,
    RefreshMemory,
    CopyDiagnostics,
    ImportLegacy,
    StartCleanup,
    ClearActivity,
    ClearHistory,
    ExportCsv,
    ExportJson,
    ToggleAlertsEnabled,
    ToggleTrayNotifications,
    ToggleQuietMode,
    AcknowledgeAlerts,
    AddSchedule,
}

/// One immutable search result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchItem {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub group: &'static str,
    pub keywords: &'static str,
    pub action: SearchAction,
}

/// The complete searchable index for the current capability set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchIndex {
    items: Vec<SearchItem>,
}

/// Title shown for a search result: the runtime discrete adapter name for
/// the discrete page, the static title otherwise.
pub fn display_title<'a>(item: &SearchItem, pages: &'a SidebarPages) -> &'a str {
    match item.action {
        SearchAction::Navigate(Page::DiscreteGpu) => pages.label_for(Page::DiscreteGpu),
        _ => item.title,
    }
}

impl SearchIndex {
    /// Builds the index for the product or diagnostic capability set.
    pub fn build(diagnostic: bool, can_import: bool) -> Self {
        let mut items = Vec::new();
        for entry in PAGE_REGISTRY.iter() {
            let keywords = if entry.page == Page::DiscreteGpu {
                "discrete gpu dedicated graphics adapter video memory"
            } else {
                entry.page.subtitle()
            };
            items.push(SearchItem {
                title: entry.label,
                subtitle: "Page",
                group: "Pages",
                keywords,
                action: SearchAction::Navigate(entry.page),
            });
        }
        for row in SettingsRow::ALL {
            items.push(SearchItem {
                title: row.label(),
                subtitle: "Settings row",
                group: "Settings",
                keywords: row.keywords(),
                action: SearchAction::OpenSettingsRow(row),
            });
        }
        for (title, theme, keywords) in theme_entries() {
            items.push(SearchItem {
                title,
                subtitle: "Switch theme",
                group: "Actions",
                keywords,
                action: SearchAction::SetTheme(theme),
            });
        }
        items.push(SearchItem {
            title: "Collapse or expand sidebar",
            subtitle: "Action",
            group: "Actions",
            keywords: "brand toggle sidebar navigation collapse expand",
            action: SearchAction::ToggleSidebar,
        });
        items.push(SearchItem {
            title: "Refresh memory readings",
            subtitle: "Action",
            group: "Actions",
            keywords: "refresh reload update memory readings F5",
            action: SearchAction::RefreshMemory,
        });
        items.push(SearchItem {
            title: "Copy diagnostic details",
            subtitle: "Action",
            group: "Actions",
            keywords: "report clipboard support diagnostics",
            action: SearchAction::CopyDiagnostics,
        });

        items.push(SearchItem {
            title: "Export report as CSV",
            subtitle: "Action - opens export dialog",
            group: "Actions",
            keywords: "export report activity history csv save file",
            action: SearchAction::ExportCsv,
        });
        items.push(SearchItem {
            title: "Export report as JSON",
            subtitle: "Action - opens export dialog",
            group: "Actions",
            keywords: "export report activity history json save file",
            action: SearchAction::ExportJson,
        });

        if !diagnostic {
            items.push(SearchItem {
                title: "Start cleanup",
                subtitle: "Action - asks first",
                group: "Actions",
                keywords: "clean run optimize free memory confirm",
                action: SearchAction::StartCleanup,
            });
            items.push(SearchItem {
                title: "Toggle Start with Windows",
                subtitle: "Action",
                group: "Actions",
                keywords: "startup logon sign-in task auto start",
                action: SearchAction::ToggleAutoStart,
            });
            items.push(SearchItem {
                title: "Toggle close to tray",
                subtitle: "Action",
                group: "Actions",
                keywords: "close window tray notification area hide",
                action: SearchAction::ToggleCloseToTray,
            });
            items.push(SearchItem {
                title: "Toggle edge rail",
                subtitle: "Action",
                group: "Actions",
                keywords: "edge rail floating overlay enable show hide",
                action: SearchAction::ToggleRail,
            });
            items.push(SearchItem {
                title: "Move edge rail to the left",
                subtitle: "Action",
                group: "Actions",
                keywords: "rail side left edge placement",
                action: SearchAction::SetRailEdgeLeft,
            });
            items.push(SearchItem {
                title: "Move edge rail to the right",
                subtitle: "Action",
                group: "Actions",
                keywords: "rail side right edge placement",
                action: SearchAction::SetRailEdgeRight,
            });
            if can_import {
                items.push(SearchItem {
                    title: "Import previous cleanup choices",
                    subtitle: "Action",
                    group: "Actions",
                    keywords: "import previous old program migration selection",
                    action: SearchAction::ImportLegacy,
                });
            }
            items.push(SearchItem {
                title: "Clear activity runs",
                subtitle: "Action - asks first",
                group: "Actions",
                keywords: "clear activity runs cleanup history delete remove",
                action: SearchAction::ClearActivity,
            });
            items.push(SearchItem {
                title: "Clear history",
                subtitle: "Action - asks first",
                group: "Actions",
                keywords: "clear metric history rollups samples delete remove",
                action: SearchAction::ClearHistory,
            });
            items.push(SearchItem {
                title: "Toggle health alerts",
                subtitle: "Action",
                group: "Actions",
                keywords: "health alerts thresholds memory disk battery enable disable",
                action: SearchAction::ToggleAlertsEnabled,
            });
            items.push(SearchItem {
                title: "Toggle tray notifications",
                subtitle: "Action",
                group: "Actions",
                keywords: "tray notifications balloons alerts enable disable",
                action: SearchAction::ToggleTrayNotifications,
            });
            items.push(SearchItem {
                title: "Toggle quiet mode",
                subtitle: "Action",
                group: "Actions",
                keywords: "quiet mode silence alerts notifications enable disable",
                action: SearchAction::ToggleQuietMode,
            });
            items.push(SearchItem {
                title: "Acknowledge alerts",
                subtitle: "Action",
                group: "Actions",
                keywords: "acknowledge dismiss alerts health clear",
                action: SearchAction::AcknowledgeAlerts,
            });
            items.push(SearchItem {
                title: "Add cleanup schedule",
                subtitle: "Action",
                group: "Actions",
                keywords: "add cleanup schedule interval sign-in low memory task automatic",
                action: SearchAction::AddSchedule,
            });
        }
        Self { items }
    }

    pub fn items(&self) -> &[SearchItem] {
        &self.items
    }

    /// Case-insensitive, token-filtered results ordered by match quality.
    pub fn filter(&self, query: &str) -> Vec<SearchItem> {
        self.filter_for(query, &SidebarPages::all_pages())
    }

    /// Filters with hidden routes omitted, such as the discrete page when no
    /// discrete adapter is present, and matching the runtime adapter name.
    pub fn filter_for(&self, query: &str, pages: &SidebarPages) -> Vec<SearchItem> {
        let visible: Vec<(usize, &SearchItem)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| match item.action {
                SearchAction::Navigate(page) => pages.shows(page),
                _ => true,
            })
            .collect();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return visible.into_iter().map(|(_, item)| *item).collect();
        }
        let lower = trimmed.to_lowercase();
        let tokens: Vec<&str> = lower.split_whitespace().collect();
        let mut scored: Vec<(u8, usize, SearchItem)> = visible
            .into_iter()
            .filter_map(|(index, item)| {
                let title_text = display_title(item, pages);
                let title = title_text.to_lowercase();
                let haystack = format!(
                    "{} {} {} {} {}",
                    title_text, item.title, item.subtitle, item.group, item.keywords
                )
                .to_lowercase();
                if !tokens.iter().all(|token| haystack.contains(token)) {
                    return None;
                }
                let score = if title.starts_with(&lower) {
                    0
                } else if title.contains(&lower) {
                    1
                } else if haystack.starts_with(&lower) {
                    2
                } else {
                    3
                };
                Some((score, index, *item))
            })
            .collect();
        scored.sort_by_key(|(score, index, _)| (*score, *index));
        scored.into_iter().map(|(_, _, item)| item).collect()
    }

    /// Returns the selected item for a query, clamped to the result list.
    pub fn selected_item(&self, query: &str, selection: usize) -> Option<SearchItem> {
        let results = self.filter(query);
        selected_index(selection, results.len()).and_then(|index| results.get(index).copied())
    }
}

fn theme_entries() -> [(&'static str, AppTheme, &'static str); 4] {
    [
        (
            "Use Light theme",
            AppTheme::Light,
            "switch theme light appearance colours",
        ),
        (
            "Use Dark theme",
            AppTheme::Dark,
            "switch theme dark appearance colours",
        ),
        (
            "Use AMOLED theme",
            AppTheme::Amoled,
            "switch theme amoled true black dark appearance",
        ),
        (
            "Use System theme",
            AppTheme::System,
            "switch theme system follow Windows appearance",
        ),
    ]
}

/// Wraps a selection move across the filtered result list.
pub fn move_selection(current: usize, delta: i32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let count = count as i64;
    let current = if current < count as usize {
        current as i64
    } else {
        0
    };
    (current + delta as i64).rem_euclid(count) as usize
}

/// Returns the selection index only when it lies inside `count`.
pub fn selected_index(selection: usize, count: usize) -> Option<usize> {
    if count == 0 || selection >= count {
        None
    } else {
        Some(selection)
    }
}

/// Visible result window around the selected item for a fixed row capacity.
pub fn visible_result_range(total: usize, selection: usize, visible: usize) -> (usize, usize) {
    if total == 0 || visible == 0 {
        return (0, 0);
    }
    let visible = visible.min(total);
    if selection >= total {
        return (0, visible);
    }
    let mut start = 0usize;
    if selection >= visible {
        start = selection + 1 - visible;
    }
    let max_start = total - visible;
    if start > max_start {
        start = max_start;
    }
    (start, visible)
}

/// Session state of the search overlay, mirrored into `Shell` UI state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchModel {
    pub open: bool,
    pub query: String,
    pub selection: usize,
}

impl SearchModel {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selection = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selection = 0;
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selection = 0;
    }

    pub fn set_selection(&mut self, selection: usize, count: usize) {
        self.selection = if count == 0 {
            0
        } else {
            selection.min(count - 1)
        };
    }

    pub fn move_selection(&mut self, delta: i32, count: usize) {
        self.selection = move_selection(self.selection, delta, count);
    }

    pub fn selected_index(&self, count: usize) -> Option<usize> {
        selected_index(self.selection, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_node_ids_round_trip_and_reject_other_ids() {
        assert_eq!(result_node_id(0), "search-result-0");
        assert_eq!(result_node_id(12), "search-result-12");
        assert_eq!(result_index_from_node_id("search-result-0"), Some(0));
        assert_eq!(result_index_from_node_id("search-result-12"), Some(12));
        assert_eq!(result_index_from_node_id("search-result-"), None);
        assert_eq!(result_index_from_node_id("search-result-x"), None);
        assert_eq!(result_index_from_node_id("search-result-12x"), None);
        assert_eq!(result_index_from_node_id("search-input"), None);
    }

    #[test]
    fn index_lists_every_page_and_implemented_settings_row() {
        let index = SearchIndex::build(false, true);
        let pages = index
            .items()
            .iter()
            .filter(|item| matches!(item.action, SearchAction::Navigate(_)))
            .count();
        assert_eq!(pages, PAGE_REGISTRY.len());
        for row in SettingsRow::ALL {
            assert!(index
                .items()
                .iter()
                .any(|item| { item.action == SearchAction::OpenSettingsRow(row) }));
        }
        for theme in [
            AppTheme::Light,
            AppTheme::Dark,
            AppTheme::Amoled,
            AppTheme::System,
        ] {
            assert!(index
                .items()
                .iter()
                .any(|item| item.action == SearchAction::SetTheme(theme)));
        }
    }

    #[test]
    fn diagnostic_index_omits_capability_absent_actions() {
        let index = SearchIndex::build(true, false);
        for item in index.items() {
            assert_ne!(item.action, SearchAction::StartCleanup);
            assert_ne!(item.action, SearchAction::ImportLegacy);
            assert_ne!(item.action, SearchAction::ToggleAutoStart);
            assert_ne!(item.action, SearchAction::ToggleCloseToTray);
            assert_ne!(item.action, SearchAction::ToggleRail);
            assert_ne!(item.action, SearchAction::ClearActivity);
            assert_ne!(item.action, SearchAction::ClearHistory);
            assert_ne!(item.action, SearchAction::ToggleAlertsEnabled);
            assert_ne!(item.action, SearchAction::ToggleTrayNotifications);
            assert_ne!(item.action, SearchAction::ToggleQuietMode);
            assert_ne!(item.action, SearchAction::AcknowledgeAlerts);
            assert_ne!(item.action, SearchAction::AddSchedule);
        }
        // Export is available in the diagnostic build too: it saves the
        // in-memory report through the same native dialog.
        for action in [SearchAction::ExportCsv, SearchAction::ExportJson] {
            assert!(index.items().iter().any(|item| item.action == action));
        }
        let product = SearchIndex::build(false, true);
        for action in [
            SearchAction::StartCleanup,
            SearchAction::ImportLegacy,
            SearchAction::ClearActivity,
            SearchAction::ClearHistory,
            SearchAction::ExportCsv,
            SearchAction::ExportJson,
            SearchAction::ToggleAlertsEnabled,
            SearchAction::ToggleTrayNotifications,
            SearchAction::ToggleQuietMode,
            SearchAction::AcknowledgeAlerts,
            SearchAction::AddSchedule,
        ] {
            assert!(product.items().iter().any(|item| item.action == action));
        }
    }

    #[test]
    fn product_actions_are_filterable_without_displacing_existing_results() {
        let index = SearchIndex::build(false, true);
        assert_eq!(
            index
                .selected_item("clear history", 0)
                .map(|item| item.action),
            Some(SearchAction::ClearHistory)
        );
        assert_eq!(
            index
                .selected_item("export report json", 0)
                .map(|item| item.action),
            Some(SearchAction::ExportJson)
        );
        assert_eq!(
            index.selected_item("quiet mode", 0).map(|item| item.action),
            Some(SearchAction::ToggleQuietMode)
        );
        assert_eq!(
            index
                .selected_item("start cleanup", 0)
                .map(|item| item.action),
            Some(SearchAction::StartCleanup)
        );
        assert_eq!(
            index.selected_item("", 0).map(|item| item.action),
            Some(SearchAction::Navigate(Page::Overview))
        );
    }

    #[test]
    fn filter_is_case_insensitive_and_requires_every_token() {
        let index = SearchIndex::build(false, true);
        let results = index.filter("RAIL SIZE");
        assert!(!results.is_empty());
        assert!(results
            .iter()
            .any(|item| item.action == SearchAction::OpenSettingsRow(SettingsRow::RailSize)));
        assert!(index.filter("zzz-no-match").is_empty());
        assert_eq!(index.filter("   ").len(), index.items().len());
        let theme = index.filter("amoled theme");
        assert_eq!(
            theme.first().map(|item| item.action),
            Some(SearchAction::SetTheme(AppTheme::Amoled))
        );
    }

    #[test]
    fn scale_settings_rows_are_searchable_with_keywords_and_target_ids() {
        let index = SearchIndex::build(false, true);
        for (query, row) in [
            ("app ui scale", SettingsRow::AppUiScale),
            ("zoom", SettingsRow::AppUiScale),
            ("app text scale", SettingsRow::AppTextScale),
            ("font size", SettingsRow::AppTextScale),
            ("rail text scale", SettingsRow::RailTextScale),
            ("rail label", SettingsRow::RailTextScale),
        ] {
            let results = index.filter(query);
            assert!(
                results
                    .iter()
                    .any(|item| item.action == SearchAction::OpenSettingsRow(row)),
                "query {query:?} did not include {row:?}"
            );
        }
        assert_eq!(SettingsRow::AppUiScale.target_id(), "settings-app-ui-scale");
        assert_eq!(
            SettingsRow::AppTextScale.target_id(),
            "settings-app-text-scale"
        );
        assert_eq!(
            SettingsRow::RailTextScale.target_id(),
            "settings-rail-text-scale"
        );
        assert_eq!(SettingsRow::AppUiScale.label(), "App UI scale");
        assert_eq!(SettingsRow::AppTextScale.label(), "App text scale");
        assert_eq!(SettingsRow::RailTextScale.label(), "Rail text scale");
    }

    #[test]
    fn hidden_discrete_page_is_not_searchable_and_visible_one_uses_runtime_name() {
        let index = SearchIndex::build(false, true);
        let hidden = SidebarPages::without_discrete_gpu();
        let hidden_results = index.filter_for("discrete", &hidden);
        assert!(!hidden_results
            .iter()
            .any(|item| item.action == SearchAction::Navigate(Page::DiscreteGpu)));
        let all_visible = index.filter_for("", &hidden);
        assert_eq!(all_visible.len(), index.items().len() - 1);

        let pages = SidebarPages::with_discrete_name("Runtime Test Adapter");
        let by_name = index.filter_for("runtime test", &pages);
        let result = by_name
            .iter()
            .find(|item| item.action == SearchAction::Navigate(Page::DiscreteGpu))
            .copied()
            .expect("discrete result matched runtime adapter name");
        assert_eq!(display_title(&result, &pages), "Runtime Test Adapter");
        assert_eq!(
            display_title(
                &SearchItem {
                    title: "Plain",
                    subtitle: "Page",
                    group: "Pages",
                    keywords: "plain",
                    action: SearchAction::Navigate(Page::Overview),
                },
                &pages
            ),
            "Plain"
        );
        let generic = index.filter_for("discrete gpu", &pages);
        assert!(generic
            .iter()
            .any(|item| item.action == SearchAction::Navigate(Page::DiscreteGpu)));
    }

    #[test]
    fn selection_wraps_and_empty_results_have_no_selection() {
        assert_eq!(move_selection(0, -1, 3), 2);
        assert_eq!(move_selection(2, 1, 3), 0);
        assert_eq!(move_selection(5, 1, 3), 1);
        assert_eq!(move_selection(0, 1, 0), 0);
        assert_eq!(selected_index(0, 0), None);
        assert_eq!(selected_index(3, 3), None);
        assert_eq!(selected_index(2, 3), Some(2));
    }

    #[test]
    fn model_resets_query_and_selection_on_open_and_close() {
        let mut model = SearchModel::default();
        assert!(!model.open);
        model.open();
        assert!(model.open);
        model.set_query("memory");
        model.move_selection(2, 4);
        assert_eq!(model.selection, 2);
        model.set_selection(99, 4);
        assert_eq!(model.selection, 3);
        model.close();
        assert!(!model.open);
        assert!(model.query.is_empty());
        assert_eq!(model.selection, 0);
    }

    #[test]
    fn visible_window_keeps_selection_inside_the_rows() {
        assert_eq!(visible_result_range(0, 0, 5), (0, 0));
        assert_eq!(visible_result_range(10, 0, 4), (0, 4));
        assert_eq!(visible_result_range(10, 5, 4), (2, 4));
        assert_eq!(visible_result_range(10, 9, 4), (6, 4));
        assert_eq!(visible_result_range(3, 2, 4), (0, 3));
        assert_eq!(visible_result_range(10, 20, 4), (0, 4));
    }

    #[test]
    fn selected_item_returns_the_matching_action() {
        let index = SearchIndex::build(false, true);
        let item = index.selected_item("start cleanup", 0).unwrap();
        assert_eq!(item.action, SearchAction::StartCleanup);
        assert_eq!(index.selected_item("", 0).map(|item| item.action), {
            Some(SearchAction::Navigate(Page::Overview))
        });
        assert!(index.selected_item("nothing-matches-this", 0).is_none());
    }
}
