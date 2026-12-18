//! Focus order, overlay input capture and restore-focus rules for the shell.
//!
//! Pure state: painting and Win32 message handling read it, and unit tests
//! exercise it without a window or render target.

/// Stable identifier of a focusable control or region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FocusId(&'static str);

impl FocusId {
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// What kind of overlay currently captures input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Search,
    Dialog,
}

#[derive(Clone, Debug)]
struct OverlayLayer {
    kind: OverlayKind,
    order: Vec<FocusId>,
    active: Option<FocusId>,
    restore: Option<FocusId>,
}

/// Focus order and overlay capture stack.
///
/// An overlay keeps its own focus order; while any overlay is open the base
/// page order cannot receive focus or navigation. Closing an overlay restores
/// the item that was focused when it opened, falling back to the first item of
/// the base order if that item no longer exists.
#[derive(Clone, Debug, Default)]
pub struct FocusState {
    order: Vec<FocusId>,
    active: Option<FocusId>,
    overlays: Vec<OverlayLayer>,
}

impl FocusState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the focus order of the current layer. The active item is kept
    /// when it is still present; otherwise the first item receives focus.
    pub fn set_order(&mut self, order: impl IntoIterator<Item = FocusId>) {
        let order: Vec<FocusId> = order.into_iter().collect();
        let active = self
            .active()
            .filter(|current| order.contains(current))
            .or_else(|| order.first().copied());
        if let Some(layer) = self.overlays.last_mut() {
            layer.order = order;
            layer.active = active;
        } else {
            self.order = order;
            self.active = active;
        }
    }

    pub fn order(&self) -> &[FocusId] {
        self.overlays
            .last()
            .map(|layer| layer.order.as_slice())
            .unwrap_or(self.order.as_slice())
    }

    pub fn active(&self) -> Option<FocusId> {
        self.overlays
            .last()
            .and_then(|layer| layer.active)
            .or(self.active)
    }

    /// Focuses a known id in the current layer. Unknown ids are ignored.
    pub fn focus(&mut self, id: FocusId) -> bool {
        if !self.current_order_contains(id) {
            return false;
        }
        if let Some(layer) = self.overlays.last_mut() {
            layer.active = Some(id);
        } else {
            self.active = Some(id);
        }
        true
    }

    /// Moves focus through the current order, wrapping at both ends.
    pub fn move_by(&mut self, delta: i32) -> Option<FocusId> {
        let order = self.current_order();
        if order.is_empty() {
            return None;
        }
        let current = self
            .active()
            .and_then(|active| order.iter().position(|id| *id == active))
            .unwrap_or(0);
        let len = order.len() as i32;
        let next = (current as i32 + delta).rem_euclid(len) as usize;
        let id = order[next];
        self.focus(id);
        Some(id)
    }

    pub fn focus_next(&mut self) -> Option<FocusId> {
        self.move_by(1)
    }

    pub fn focus_previous(&mut self) -> Option<FocusId> {
        self.move_by(-1)
    }

    pub fn focus_first(&mut self) -> Option<FocusId> {
        let first = self.current_order().first().copied()?;
        self.focus(first);
        Some(first)
    }

    pub fn focus_last(&mut self) -> Option<FocusId> {
        let last = self.current_order().last().copied()?;
        self.focus(last);
        Some(last)
    }

    /// Opens an overlay that captures input from its first visible frame.
    /// Returns false when an overlay is already open, so callers keep the
    /// existing capture layer rather than replacing it implicitly.
    pub fn open_overlay(
        &mut self,
        kind: OverlayKind,
        order: impl IntoIterator<Item = FocusId>,
    ) -> bool {
        if !self.overlays.is_empty() {
            return false;
        }
        let order: Vec<FocusId> = order.into_iter().collect();
        let restore = self.active;
        let active = order.first().copied();
        self.overlays.push(OverlayLayer {
            kind,
            order,
            active,
            restore,
        });
        true
    }

    /// Closes the top overlay and restores the saved base focus. Returns the
    /// restored item, if any.
    pub fn close_overlay(&mut self) -> Option<FocusId> {
        let layer = self.overlays.pop()?;
        if !self.overlays.is_empty() {
            return self.active();
        }
        let restored = layer
            .restore
            .filter(|saved| self.order.contains(saved))
            .or_else(|| self.order.first().copied());
        self.active = restored;
        restored
    }

    /// Closes an overlay only when its kind matches the top layer.
    pub fn close_overlay_of(&mut self, kind: OverlayKind) -> Option<FocusId> {
        if self.overlay_kind() == Some(kind) {
            self.close_overlay()
        } else {
            None
        }
    }

    pub fn overlay_kind(&self) -> Option<OverlayKind> {
        self.overlays.last().map(|layer| layer.kind)
    }

    pub fn overlay_depth(&self) -> usize {
        self.overlays.len()
    }

    /// Whether pointer and keyboard input belongs to an overlay right now.
    pub fn captures_input(&self) -> bool {
        !self.overlays.is_empty()
    }

    fn current_order(&self) -> &[FocusId] {
        self.order()
    }

    fn current_order_contains(&self, id: FocusId) -> bool {
        self.current_order().contains(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&'static str]) -> Vec<FocusId> {
        names.iter().map(|name| FocusId::new(name)).collect()
    }

    #[test]
    fn focus_order_wraps_and_ignores_unknown_ids() {
        let mut focus = FocusState::new();
        let order = ids(&["search", "nav-overview", "clean-settings"]);
        focus.set_order(order.clone());
        assert_eq!(focus.active(), Some(order[0]));
        assert!(focus.focus(FocusId::new("clean-settings")));
        assert!(!focus.focus(FocusId::new("missing")));
        assert_eq!(focus.focus_next(), Some(order[0]));
        assert_eq!(focus.focus_previous(), Some(order[2]));
        assert_eq!(focus.focus_first(), Some(order[0]));
        assert_eq!(focus.focus_last(), Some(order[2]));
        assert_eq!(focus.order(), order.as_slice());
    }

    #[test]
    fn empty_order_has_no_focus() {
        let mut focus = FocusState::new();
        focus.set_order([]);
        assert_eq!(focus.active(), None);
        assert_eq!(focus.focus_next(), None);
        assert_eq!(focus.close_overlay(), None);
    }

    #[test]
    fn overlay_captures_input_and_restores_focus_when_closed() {
        let mut focus = FocusState::new();
        let base = ids(&["search", "nav", "refresh"]);
        focus.set_order(base.clone());
        focus.focus(FocusId::new("nav"));
        let palette = ids(&["search-input", "search-result-1", "search-result-2"]);
        assert!(focus.open_overlay(OverlayKind::Search, palette.clone()));
        assert!(focus.captures_input());
        assert_eq!(focus.overlay_kind(), Some(OverlayKind::Search));
        assert_eq!(focus.active(), Some(palette[0]));
        assert!(!focus.focus(FocusId::new("refresh")));
        assert_eq!(focus.focus_next(), Some(palette[1]));
        assert_eq!(focus.focus_previous(), Some(palette[0]));
        assert_eq!(focus.close_overlay(), Some(FocusId::new("nav")));
        assert!(!focus.captures_input());
        assert_eq!(focus.active(), Some(FocusId::new("nav")));
    }

    #[test]
    fn opening_a_second_overlay_is_refused_until_the_first_closes() {
        let mut focus = FocusState::new();
        focus.set_order(ids(&["page"]));
        focus.open_overlay(OverlayKind::Search, ids(&["query"]));
        assert!(!focus.open_overlay(OverlayKind::Dialog, ids(&["confirm"])));
        assert_eq!(focus.overlay_depth(), 1);
        assert_eq!(focus.overlay_kind(), Some(OverlayKind::Search));
        assert_eq!(focus.close_overlay_of(OverlayKind::Dialog), None);
        assert_eq!(focus.overlay_depth(), 1);
        assert_eq!(
            focus.close_overlay_of(OverlayKind::Search),
            Some(FocusId::new("page"))
        );
        assert_eq!(focus.overlay_depth(), 0);
    }

    #[test]
    fn closing_an_overlay_falls_back_when_saved_focus_is_gone() {
        let mut focus = FocusState::new();
        focus.set_order(ids(&["old", "first"]));
        focus.focus(FocusId::new("old"));
        assert!(focus.open_overlay(OverlayKind::Dialog, ids(&["confirm"])));
        // The page behind the overlay rebuilds its controls while it is open.
        focus.order = ids(&["first"]);
        assert_eq!(focus.close_overlay(), Some(FocusId::new("first")));
        assert_eq!(focus.active(), Some(FocusId::new("first")));
    }

    #[test]
    fn overlay_order_changes_stay_inside_the_overlay() {
        let mut focus = FocusState::new();
        focus.set_order(ids(&["base-1", "base-2"]));
        focus.open_overlay(OverlayKind::Search, ids(&["query"]));
        focus.set_order(ids(&["query", "result"]));
        assert_eq!(focus.active(), Some(FocusId::new("query")));
        assert_eq!(focus.focus_next(), Some(FocusId::new("result")));
        assert_eq!(focus.order().len(), 2);
        focus.close_overlay();
        assert_eq!(focus.order().len(), 2);
        assert_eq!(focus.active(), Some(FocusId::new("base-1")));
    }
}
