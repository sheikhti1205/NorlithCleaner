//! Accessibility tree model and UI Automation provider.
//!
//! The tree model is pure: layout code and tests can build and update nodes
//! without touching Win32. The provider exposes the same tree through UI
//! Automation for `WM_GETOBJECT`; UIA actions are queued for the host to drain
//! with [`A11yProvider::pending_action`] rather than calling host state directly.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use windows::core::{Error, IUnknown, Interface, BSTR};
use windows::Win32::Foundation::{
    E_FAIL, HWND, LPARAM, LRESULT, VARIANT_FALSE, VARIANT_TRUE, WPARAM,
};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_ARRAY, VT_BOOL, VT_BSTR, VT_EMPTY,
    VT_I4, VT_R8,
};
use windows::Win32::UI::Accessibility::{
    AutomationIdentifierType_Property, ControlType_Property_GUID, ExpandCollapseState,
    ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, ExpandCollapseState_LeafNode,
    IExpandCollapseProvider, IExpandCollapseProvider_Impl, IInvokeProvider, IInvokeProvider_Impl,
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, IToggleProvider,
    IToggleProvider_Impl, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_ServerSideProvider,
    ToggleState, ToggleState_Indeterminate, ToggleState_Off, ToggleState_On,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_ExpandCollapsePatternId, UIA_FrameworkIdPropertyId, UIA_GroupControlTypeId,
    UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId, UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsTogglePatternAvailablePropertyId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ScrollBarControlTypeId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId, UIA_SliderControlTypeId,
    UIA_StatusBarControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId,
    UIA_TextControlTypeId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId,
    UIA_ValueValuePropertyId, UIA_WindowControlTypeId, UiaAppendRuntimeId, UiaHostProviderFromHwnd,
    UiaLookupId, UiaRect, UiaReturnRawElementProvider, UiaRootObjectId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};

/// A UI Automation control type for an accessibility element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yRole {
    Button,
    Link,
    Tab,
    TabItem,
    Toggle,
    CheckBox,
    Slider,
    ScrollBar,
    List,
    ListItem,
    Edit,
    Text,
    Pane,
    Group,
    Dialog,
    Chart,
    Status,
    Sidebar,
}

impl A11yRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            A11yRole::Button => "button",
            A11yRole::Link => "link",
            A11yRole::Tab => "tab",
            A11yRole::TabItem => "tab-item",
            A11yRole::Toggle => "toggle",
            A11yRole::CheckBox => "checkbox",
            A11yRole::Slider => "slider",
            A11yRole::ScrollBar => "scrollbar",
            A11yRole::List => "list",
            A11yRole::ListItem => "list-item",
            A11yRole::Edit => "edit",
            A11yRole::Text => "text",
            A11yRole::Pane => "pane",
            A11yRole::Group => "group",
            A11yRole::Dialog => "dialog",
            A11yRole::Chart => "chart",
            A11yRole::Status => "status",
            A11yRole::Sidebar => "sidebar",
        }
    }

    pub const fn control_type_id(self) -> i32 {
        match self {
            A11yRole::Button | A11yRole::Toggle => UIA_ButtonControlTypeId.0,
            A11yRole::Link => UIA_HyperlinkControlTypeId.0,
            A11yRole::Tab => UIA_TabControlTypeId.0,
            A11yRole::TabItem => UIA_TabItemControlTypeId.0,
            A11yRole::CheckBox => UIA_CheckBoxControlTypeId.0,
            A11yRole::Slider => UIA_SliderControlTypeId.0,
            A11yRole::ScrollBar => UIA_ScrollBarControlTypeId.0,
            A11yRole::List => UIA_ListControlTypeId.0,
            A11yRole::ListItem => UIA_ListItemControlTypeId.0,
            A11yRole::Edit => UIA_EditControlTypeId.0,
            A11yRole::Text => UIA_TextControlTypeId.0,
            A11yRole::Pane => UIA_PaneControlTypeId.0,
            A11yRole::Group => UIA_GroupControlTypeId.0,
            A11yRole::Dialog => UIA_WindowControlTypeId.0,
            A11yRole::Chart => UIA_ImageControlTypeId.0,
            A11yRole::Status => UIA_StatusBarControlTypeId.0,
            A11yRole::Sidebar => UIA_PaneControlTypeId.0,
        }
    }
}

/// An action the host can perform for an accessibility node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yAction {
    Invoke,
    Toggle,
    Expand,
    Collapse,
    Select,
    SetFocus,
    Scroll,
}

impl A11yAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            A11yAction::Invoke => "invoke",
            A11yAction::Toggle => "toggle",
            A11yAction::Expand => "expand",
            A11yAction::Collapse => "collapse",
            A11yAction::Select => "select",
            A11yAction::SetFocus => "set-focus",
            A11yAction::Scroll => "scroll",
        }
    }

    pub const fn uia_pattern_id(self) -> Option<i32> {
        match self {
            A11yAction::Invoke => Some(UIA_InvokePatternId.0),
            A11yAction::Toggle => Some(UIA_TogglePatternId.0),
            A11yAction::Expand | A11yAction::Collapse => Some(UIA_ExpandCollapsePatternId.0),
            A11yAction::Select => Some(UIA_SelectionItemPatternId.0),
            A11yAction::SetFocus | A11yAction::Scroll => None,
        }
    }
}

/// Client-area bounds of a node in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yBounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl A11yBounds {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        self.w > 0.0
            && self.h > 0.0
            && px >= self.x
            && py >= self.y
            && px < self.x + self.w
            && py < self.y + self.h
    }
}

/// Accessibility state of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct A11yState {
    pub enabled: bool,
    pub focusable: bool,
    pub focused: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub offscreen: bool,
    pub read_only: bool,
    pub busy: bool,
}

impl Default for A11yState {
    fn default() -> Self {
        Self {
            enabled: true,
            focusable: true,
            focused: false,
            checked: None,
            expanded: None,
            selected: None,
            offscreen: false,
            read_only: false,
            busy: false,
        }
    }
}

impl A11yState {
    /// Compact state tokens for probe output and tests.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        parts.push(if self.enabled { "enabled" } else { "disabled" }.to_string());
        if self.focusable {
            parts.push("focusable".to_string());
        }
        if self.focused {
            parts.push("focused".to_string());
        }
        if let Some(checked) = self.checked {
            parts.push(if checked { "checked" } else { "unchecked" }.to_string());
        }
        if let Some(expanded) = self.expanded {
            parts.push(if expanded { "expanded" } else { "collapsed" }.to_string());
        }
        if let Some(selected) = self.selected {
            parts.push(if selected { "selected" } else { "unselected" }.to_string());
        }
        if self.offscreen {
            parts.push("offscreen".to_string());
        }
        if self.read_only {
            parts.push("read-only".to_string());
        }
        if self.busy {
            parts.push("busy".to_string());
        }
        parts.join(",")
    }
}

/// One element in the accessibility tree.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub id: String,
    pub role: A11yRole,
    pub name: String,
    pub help_text: Option<String>,
    pub value: Option<String>,
    pub bounds: A11yBounds,
    pub state: A11yState,
    pub actions: Vec<A11yAction>,
    pub children: Vec<usize>,
}

impl A11yNode {
    pub fn new(id: impl Into<String>, role: A11yRole, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role,
            name: name.into(),
            help_text: None,
            value: None,
            bounds: A11yBounds::default(),
            state: A11yState::default(),
            actions: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn with_bounds(mut self, bounds: A11yBounds) -> Self {
        self.bounds = bounds;
        self
    }

    pub fn with_help_text(mut self, text: impl Into<String>) -> Self {
        self.help_text = Some(text.into());
        self
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_state(mut self, state: A11yState) -> Self {
        self.state = state;
        self
    }

    pub fn with_action(mut self, action: A11yAction) -> Self {
        if !self.actions.contains(&action) {
            self.actions.push(action);
        }
        self
    }

    pub fn with_actions(mut self, actions: impl IntoIterator<Item = A11yAction>) -> Self {
        for action in actions {
            self = self.with_action(action);
        }
        self
    }
}

/// The accessibility tree for one window.
#[derive(Clone, Debug)]
pub struct A11yTree {
    pub nodes: Vec<A11yNode>,
    pub focus_order: Vec<usize>,
    pub root: usize,
}

impl Default for A11yTree {
    fn default() -> Self {
        Self::new()
    }
}

impl A11yTree {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            focus_order: Vec::new(),
            root: 0,
        }
    }

    pub fn with_root(role: A11yRole, name: impl Into<String>) -> Self {
        let mut tree = Self::new();
        let root_node = A11yNode::new("root", role, name).with_state(passive_state());
        let root = tree.add_node(None, root_node);
        tree.root = root;
        tree
    }

    /// Adds a node, linking it under `parent` when given. A parentless node
    /// becomes the root only when the tree was empty.
    pub fn add_node(&mut self, parent: Option<usize>, node: A11yNode) -> usize {
        let index = self.nodes.len();
        let was_empty = self.nodes.is_empty();
        self.nodes.push(node);
        if let Some(parent) = parent {
            if let Some(parent_node) = self.nodes.get_mut(parent) {
                parent_node.children.push(index);
            }
        } else if was_empty {
            self.root = index;
        }
        index
    }

    pub fn add_child(&mut self, parent: usize, node: A11yNode) -> usize {
        self.add_node(Some(parent), node)
    }

    pub fn node(&self, index: usize) -> Option<&A11yNode> {
        self.nodes.get(index)
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    pub fn node_by_id(&self, id: &str) -> Option<&A11yNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn parent_of(&self, index: usize) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| node.children.contains(&index))
    }

    pub fn first_child(&self, index: usize) -> Option<usize> {
        self.nodes.get(index)?.children.first().copied()
    }

    pub fn last_child(&self, index: usize) -> Option<usize> {
        self.nodes.get(index)?.children.last().copied()
    }

    pub fn sibling(&self, index: usize, delta: isize) -> Option<usize> {
        let parent = self.parent_of(index)?;
        let children = &self.nodes.get(parent)?.children;
        let position = children.iter().position(|&child| child == index)?;
        let next = position as isize + delta;
        if next < 0 || next as usize >= children.len() {
            None
        } else {
            Some(children[next as usize])
        }
    }

    pub fn set_bounds(&mut self, index: usize, bounds: A11yBounds) -> bool {
        match self.nodes.get_mut(index) {
            Some(node) => {
                node.bounds = bounds;
                true
            }
            None => false,
        }
    }

    pub fn set_bounds_by_id(&mut self, id: &str, bounds: A11yBounds) -> bool {
        match self.find(id) {
            Some(index) => self.set_bounds(index, bounds),
            None => false,
        }
    }

    pub fn set_state(&mut self, index: usize, state: A11yState) -> bool {
        match self.nodes.get_mut(index) {
            Some(node) => {
                node.state = state;
                true
            }
            None => false,
        }
    }

    pub fn update_state(&mut self, index: usize, update: impl FnOnce(&mut A11yState)) -> bool {
        match self.nodes.get_mut(index) {
            Some(node) => {
                update(&mut node.state);
                true
            }
            None => false,
        }
    }

    pub fn update_state_by_id(&mut self, id: &str, update: impl FnOnce(&mut A11yState)) -> bool {
        match self.find(id) {
            Some(index) => self.update_state(index, update),
            None => false,
        }
    }

    /// Focuses one node and clears focus from all others.
    pub fn set_focus(&mut self, target: Option<usize>) -> bool {
        if let Some(index) = target {
            if index >= self.nodes.len() {
                return false;
            }
        }
        for node in &mut self.nodes {
            node.state.focused = false;
        }
        if let Some(index) = target {
            self.nodes[index].state.focused = true;
        }
        true
    }

    pub fn focused(&self) -> Option<usize> {
        self.nodes.iter().position(|node| node.state.focused)
    }

    /// Mirrors the host's active focus id into the tree. Unknown ids clear
    /// focus so stale focus is not reported.
    pub fn sync_from_focus(&mut self, active: Option<&str>) -> Option<usize> {
        let target = active.and_then(|id| self.find(id));
        self.set_focus(target);
        target
    }

    /// Rebuilds the focus order from enabled, focusable nodes in tree order.
    pub fn rebuild_focus_order(&mut self) {
        self.focus_order = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.state.focusable && node.state.enabled)
            .map(|(index, _)| index)
            .collect();
    }

    /// Sets an explicit focus order, dropping out-of-range and duplicate ids.
    pub fn set_focus_order(&mut self, order: impl IntoIterator<Item = usize>) {
        self.focus_order.clear();
        for index in order {
            if index < self.nodes.len() && !self.focus_order.contains(&index) {
                self.focus_order.push(index);
            }
        }
    }

    pub fn focus_nodes(&self) -> impl Iterator<Item = (usize, &A11yNode)> + '_ {
        self.focus_order
            .iter()
            .filter_map(move |&index| self.nodes.get(index).map(|node| (index, node)))
    }

    /// Returns the topmost visible node containing the client point.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<usize> {
        self.nodes
            .iter()
            .enumerate()
            .rev()
            .find(|(_, node)| !node.state.offscreen && node.bounds.contains(x, y))
            .map(|(index, _)| index)
    }

    /// One debug/probe line for a node.
    pub fn node_summary(&self, index: usize) -> Option<String> {
        let node = self.nodes.get(index)?;
        let bounds = format!(
            "{:.1},{:.1},{:.1},{:.1}",
            node.bounds.x, node.bounds.y, node.bounds.w, node.bounds.h
        );
        let actions = if node.actions.is_empty() {
            "-".to_string()
        } else {
            node.actions
                .iter()
                .map(|action| action.as_str())
                .collect::<Vec<_>>()
                .join(",")
        };
        Some(format!(
            "{} | {} | {} | {} | {} | {}",
            node.id,
            node.role.as_str(),
            node.name,
            bounds,
            node.state.summary(),
            actions
        ))
    }

    pub fn summary(&self) -> String {
        (0..self.nodes.len())
            .filter_map(|index| self.node_summary(index))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl fmt::Display for A11yTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

fn passive_state() -> A11yState {
    A11yState {
        focusable: false,
        ..A11yState::default()
    }
}

/// Root shell surface.
pub fn shell_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Pane, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Sidebar/navigation surface.
pub fn sidebar_node(
    id: impl Into<String>,
    name: impl Into<String>,
    bounds: A11yBounds,
) -> A11yNode {
    A11yNode::new(id, A11yRole::Sidebar, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Top bar surface.
pub fn topbar_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Pane, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Page content surface.
pub fn page_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Pane, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Editable search field.
pub fn search_field_node(
    id: impl Into<String>,
    name: impl Into<String>,
    value: impl Into<String>,
    bounds: A11yBounds,
) -> A11yNode {
    A11yNode::new(id, A11yRole::Edit, name)
        .with_value(value)
        .with_bounds(bounds)
        .with_action(A11yAction::SetFocus)
}

/// Search palette result row.
pub fn search_result_node(
    id: impl Into<String>,
    name: impl Into<String>,
    bounds: A11yBounds,
) -> A11yNode {
    A11yNode::new(id, A11yRole::ListItem, name)
        .with_bounds(bounds)
        .with_actions([A11yAction::Select, A11yAction::Invoke, A11yAction::SetFocus])
}

/// Modal dialog surface.
pub fn dialog_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Dialog, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Push button.
pub fn button_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Button, name)
        .with_bounds(bounds)
        .with_actions([A11yAction::Invoke, A11yAction::SetFocus])
}

/// Toggle or checkbox control.
pub fn toggle_node(
    id: impl Into<String>,
    name: impl Into<String>,
    checked: bool,
    bounds: A11yBounds,
) -> A11yNode {
    A11yNode::new(id, A11yRole::Toggle, name)
        .with_bounds(bounds)
        .with_state(A11yState {
            checked: Some(checked),
            ..A11yState::default()
        })
        .with_actions([A11yAction::Toggle, A11yAction::SetFocus])
}

/// Grouped card surface.
pub fn card_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Group, name)
        .with_bounds(bounds)
        .with_state(passive_state())
}

/// Read-only chart or graph surface.
pub fn chart_node(id: impl Into<String>, name: impl Into<String>, bounds: A11yBounds) -> A11yNode {
    A11yNode::new(id, A11yRole::Chart, name)
        .with_bounds(bounds)
        .with_state(A11yState {
            focusable: false,
            read_only: true,
            ..A11yState::default()
        })
}

/// An action requested through UI Automation, with its target node id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAction {
    pub node_id: String,
    pub action: A11yAction,
}

/// Shared handle that keeps the provider tree and action queue alive.
#[derive(Clone)]
pub struct A11yProvider {
    tree: Arc<Mutex<A11yTree>>,
    pending: Arc<Mutex<VecDeque<PendingAction>>>,
    hwnd_raw: Arc<Mutex<Option<usize>>>,
}

/// Creates a provider sharing `tree` with the caller.
pub fn provider_for(tree: Arc<Mutex<A11yTree>>) -> A11yProvider {
    A11yProvider::new(tree)
}

impl A11yProvider {
    pub fn new(tree: Arc<Mutex<A11yTree>>) -> Self {
        // Force UI Automation to initialize before the first WM_GETOBJECT so
        // an STA window does not take a nested UIA request mid-return.
        let _ = unsafe {
            UiaLookupId(
                AutomationIdentifierType_Property,
                &ControlType_Property_GUID,
            )
        };
        Self {
            tree,
            pending: Arc::new(Mutex::new(VecDeque::new())),
            hwnd_raw: Arc::new(Mutex::new(None)),
        }
    }

    pub fn tree(&self) -> Arc<Mutex<A11yTree>> {
        Arc::clone(&self.tree)
    }

    /// Runs a mutation against the shared tree.
    pub fn update_tree(&self, update: impl FnOnce(&mut A11yTree)) {
        let mut tree = self.tree.lock().unwrap_or_else(|err| err.into_inner());
        update(&mut tree);
    }

    pub fn replace_tree(&self, tree: A11yTree) {
        let mut shared = self.tree.lock().unwrap_or_else(|err| err.into_inner());
        *shared = tree;
    }

    pub fn snapshot(&self) -> A11yTree {
        self.tree
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    /// Queues an action for the host without calling into host state.
    pub fn queue_action(&self, node_id: impl Into<String>, action: A11yAction) {
        let mut pending = self.pending.lock().unwrap_or_else(|err| err.into_inner());
        pending.push_back(PendingAction {
            node_id: node_id.into(),
            action,
        });
    }

    /// Pops the oldest queued action and its target node id.
    pub fn pending_request(&self) -> Option<PendingAction> {
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .pop_front()
    }

    /// Pops the oldest queued action for the host to handle.
    pub fn pending_action(&self) -> Option<A11yAction> {
        self.pending_request().map(|request| request.action)
    }

    pub fn clear_pending(&self) {
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
    }

    fn root_index(&self) -> usize {
        self.tree.lock().unwrap_or_else(|err| err.into_inner()).root
    }

    fn set_hwnd(&self, hwnd: HWND) {
        let mut slot = self.hwnd_raw.lock().unwrap_or_else(|err| err.into_inner());
        *slot = Some(hwnd.0 as usize);
    }

    fn node_provider(&self, node: usize) -> NodeProvider {
        NodeProvider {
            tree: Arc::clone(&self.tree),
            pending: Arc::clone(&self.pending),
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            node,
        }
    }
}

/// Writes one diagnostic line to stderr and the shared trace file.
pub(crate) fn trace_wm_getobject(message: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("norlith-a11y-trace.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{message}");
    }
    eprintln!("{message}");
}

/// True when `WM_GETOBJECT` asks for the UI Automation root provider.
///
/// UI Automation sends `UiaRootObjectId` in the low 32 bits of `lParam`; the
/// upper bits are not part of the object identifier on 64-bit Windows.
fn is_root_object_request(lparam: LPARAM) -> bool {
    lparam.0 as i32 == UiaRootObjectId
}

/// Answers `WM_GETOBJECT` for `UiaRootObjectId` with this tree's root
/// provider. Other object ids are left to `DefWindowProcW`.
///
/// # Safety
///
/// `hwnd` must be a valid window handle and `wparam`/`lparam` must be the
/// values received with `WM_GETOBJECT`.
pub unsafe fn prepare_wm_getobject(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    provider: &A11yProvider,
) -> Option<IRawElementProviderSimple> {
    let root_match = is_root_object_request(lparam);
    trace_wm_getobject(&format!(
        "handle_wm_getobject lparam={:#x} wparam={:#x} root={root_match}",
        lparam.0, wparam.0
    ));
    if !root_match {
        return None;
    }
    provider.set_hwnd(hwnd);
    let root_provider = provider.node_provider(provider.root_index());
    Some(root_provider.into())
}

/// Answers `WM_GETOBJECT` with this tree's root provider.
///
/// # Safety
///
/// `hwnd` must be a valid window handle and `wparam`/`lparam` must be the
/// values received with `WM_GETOBJECT`.
pub unsafe fn return_raw_element_provider(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    provider: &IRawElementProviderSimple,
) -> LRESULT {
    // SAFETY: `provider` is a live COM interface for the duration of the call;
    // UIA holds its own reference through the returned provider.
    let result = unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, provider) };
    trace_wm_getobject(&format!("UiaReturnRawElementProvider -> {:#x}", result.0));
    result
}

struct NodeProvider {
    tree: Arc<Mutex<A11yTree>>,
    pending: Arc<Mutex<VecDeque<PendingAction>>>,
    hwnd_raw: Arc<Mutex<Option<usize>>>,
    node: usize,
}

windows::core::implement_decl! {
    impl NodeProvider as NodeProvider_Impl: [
        IRawElementProviderSimple,
        IRawElementProviderFragment,
        IRawElementProviderFragmentRoot,
        IInvokeProvider,
        IToggleProvider,
        IExpandCollapseProvider,
    ]
}

impl NodeProvider {
    fn copy(&self) -> Self {
        Self {
            tree: Arc::clone(&self.tree),
            pending: Arc::clone(&self.pending),
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            node: self.node,
        }
    }

    fn tree_guard(&self) -> MutexGuard<'_, A11yTree> {
        self.tree.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn node_snapshot(&self) -> Option<A11yNode> {
        self.tree_guard().nodes.get(self.node).cloned()
    }

    fn queue(&self, action: A11yAction) -> windows::core::Result<()> {
        let Some(node) = self.node_snapshot() else {
            return Err(Error::from_hresult(E_FAIL));
        };
        let mut pending = self.pending.lock().unwrap_or_else(|err| err.into_inner());
        pending.push_back(PendingAction {
            node_id: node.id,
            action,
        });
        Ok(())
    }

    fn provider_at(&self, index: Option<usize>) -> Option<NodeProvider> {
        let index = index?;
        if index >= self.tree_guard().nodes.len() {
            return None;
        }
        Some(NodeProvider {
            tree: Arc::clone(&self.tree),
            pending: Arc::clone(&self.pending),
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            node: index,
        })
    }

    fn fragment_at(
        &self,
        index: Option<usize>,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        match self.provider_at(index) {
            Some(provider) => {
                let fragment: IRawElementProviderFragment = provider.into();
                Ok(fragment)
            }
            None => Err(Error::empty()),
        }
    }

    fn runtime_id(&self) -> windows::core::Result<*mut SAFEARRAY> {
        // SAFETY: SafeArrayCreateVector returns a null pointer on failure; the
        // resulting SAFEARRAY is handed to UIA, which frees it.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(Error::from_hresult(E_FAIL));
            }
            let values = [UiaAppendRuntimeId as i32, self.node as i32];
            for (slot, value) in values.iter().enumerate() {
                let index = slot as i32;
                let put = SafeArrayPutElement(array, &index, value as *const i32 as *const c_void);
                if put.is_err() {
                    let _ = SafeArrayDestroy(array);
                    return Err(Error::from_hresult(E_FAIL));
                }
            }
            Ok(array)
        }
    }
}

fn variant_with(vt: VARENUM, value: VARIANT_0_0_0) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: core::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: value,
            }),
        },
    }
}

fn variant_empty() -> VARIANT {
    variant_with(VT_EMPTY, VARIANT_0_0_0 { llVal: 0 })
}

fn variant_i4(value: i32) -> VARIANT {
    variant_with(VT_I4, VARIANT_0_0_0 { lVal: value })
}

fn variant_bool(value: bool) -> VARIANT {
    let flag = if value { VARIANT_TRUE } else { VARIANT_FALSE };
    variant_with(VT_BOOL, VARIANT_0_0_0 { boolVal: flag })
}

fn variant_bstr(value: &str) -> VARIANT {
    variant_with(
        VT_BSTR,
        VARIANT_0_0_0 {
            bstrVal: core::mem::ManuallyDrop::new(BSTR::from(value)),
        },
    )
}

fn variant_rect(bounds: A11yBounds) -> VARIANT {
    let values = [
        bounds.x as f64,
        bounds.y as f64,
        bounds.w as f64,
        bounds.h as f64,
    ];
    // SAFETY: the SAFEARRAY is built before wrapping; on any failure it is
    // destroyed here and VT_EMPTY is returned instead.
    unsafe {
        let array = SafeArrayCreateVector(VT_R8, 0, 4);
        if array.is_null() {
            return variant_empty();
        }
        for (slot, value) in values.iter().enumerate() {
            let index = slot as i32;
            let put = SafeArrayPutElement(array, &index, value as *const f64 as *const c_void);
            if put.is_err() {
                let _ = SafeArrayDestroy(array);
                return variant_empty();
            }
        }
        variant_with(VT_ARRAY | VT_R8, VARIANT_0_0_0 { parray: array })
    }
}

#[allow(non_snake_case)]
impl IRawElementProviderSimple_Impl for NodeProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        trace_wm_getobject("ProviderOptions called");
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        let Some(node) = self.node_snapshot() else {
            return Err(Error::empty());
        };
        let supported = match patternid {
            UIA_InvokePatternId => node.actions.contains(&A11yAction::Invoke),
            UIA_TogglePatternId => node.actions.contains(&A11yAction::Toggle),
            UIA_ExpandCollapsePatternId => {
                node.actions.contains(&A11yAction::Expand)
                    || node.actions.contains(&A11yAction::Collapse)
            }
            _ => false,
        };
        if !supported {
            // Empty errors are remapped back to S_OK with a null out pointer.
            return Err(Error::empty());
        }
        let simple: IRawElementProviderSimple = self.copy().into();
        Ok(simple.cast::<IUnknown>()?)
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let Some(node) = self.node_snapshot() else {
            return Ok(variant_empty());
        };
        let variant = match propertyid {
            UIA_NamePropertyId => variant_bstr(&node.name),
            UIA_ControlTypePropertyId => variant_i4(node.role.control_type_id()),
            UIA_IsEnabledPropertyId => variant_bool(node.state.enabled),
            UIA_IsKeyboardFocusablePropertyId => variant_bool(node.state.focusable),
            UIA_HasKeyboardFocusPropertyId => variant_bool(node.state.focused),
            UIA_BoundingRectanglePropertyId => variant_rect(node.bounds),
            UIA_IsOffscreenPropertyId => variant_bool(node.state.offscreen),
            UIA_HelpTextPropertyId => variant_bstr(
                node.help_text
                    .as_deref()
                    .or(node.value.as_deref())
                    .unwrap_or(""),
            ),
            UIA_AutomationIdPropertyId => variant_bstr(&node.id),
            UIA_IsControlElementPropertyId => variant_bool(true),
            UIA_IsContentElementPropertyId => variant_bool(true),
            UIA_ValueValuePropertyId => match node.value.as_deref() {
                Some(value) => variant_bstr(value),
                None => variant_empty(),
            },
            UIA_ToggleToggleStatePropertyId => match node.state.checked {
                Some(true) => variant_i4(ToggleState_On.0),
                Some(false) => variant_i4(ToggleState_Off.0),
                None => variant_i4(ToggleState_Indeterminate.0),
            },
            UIA_ExpandCollapseExpandCollapseStatePropertyId => match node.state.expanded {
                Some(true) => variant_i4(ExpandCollapseState_Expanded.0),
                Some(false) => variant_i4(ExpandCollapseState_Collapsed.0),
                None => variant_i4(ExpandCollapseState_LeafNode.0),
            },
            UIA_SelectionItemIsSelectedPropertyId => match node.state.selected {
                Some(selected) => variant_bool(selected),
                None => variant_empty(),
            },
            UIA_IsInvokePatternAvailablePropertyId => {
                variant_bool(node.actions.contains(&A11yAction::Invoke))
            }
            UIA_IsTogglePatternAvailablePropertyId => {
                variant_bool(node.actions.contains(&A11yAction::Toggle))
            }
            UIA_IsExpandCollapsePatternAvailablePropertyId => variant_bool(
                node.actions.contains(&A11yAction::Expand)
                    || node.actions.contains(&A11yAction::Collapse),
            ),
            UIA_FrameworkIdPropertyId => variant_bstr("Norlith Cleaner"),
            UIA_ClassNamePropertyId => variant_bstr(node.role.as_str()),
            _ => variant_empty(),
        };
        Ok(variant)
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        let is_root = self.node == self.tree_guard().root;
        let result = if is_root {
            let raw = *self.hwnd_raw.lock().unwrap_or_else(|err| err.into_inner());
            match raw {
                Some(raw) => unsafe { UiaHostProviderFromHwnd(HWND(raw as *mut c_void)) },
                None => Err(Error::empty()),
            }
        } else {
            Err(Error::empty())
        };
        trace_wm_getobject(&format!(
            "HostRawElementProvider root={is_root} ok={}",
            result.is_ok()
        ));
        result
    }
}

#[allow(non_snake_case)]
impl IRawElementProviderFragment_Impl for NodeProvider_Impl {
    fn Navigate(
        &self,
        direction: NavigateDirection,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let target = {
            let tree = self.tree_guard();
            if self.node >= tree.nodes.len() {
                None
            } else if direction == NavigateDirection_FirstChild {
                tree.first_child(self.node)
            } else if direction == NavigateDirection_LastChild {
                tree.last_child(self.node)
            } else if direction == NavigateDirection_NextSibling {
                tree.sibling(self.node, 1)
            } else if direction == NavigateDirection_PreviousSibling {
                tree.sibling(self.node, -1)
            } else if direction == NavigateDirection_Parent {
                if self.node == tree.root {
                    None
                } else {
                    tree.parent_of(self.node)
                }
            } else {
                None
            }
        };
        self.fragment_at(target)
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        self.runtime_id()
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        let node = self
            .node_snapshot()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        Ok(UiaRect {
            left: node.bounds.x as f64,
            top: node.bounds.y as f64,
            width: node.bounds.w as f64,
            height: node.bounds.h as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(core::ptr::null_mut())
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        {
            let mut tree = self.tree_guard();
            if tree.nodes.get(self.node).is_none() {
                return Err(Error::from_hresult(E_FAIL));
            }
            tree.set_focus(Some(self.node));
        }
        self.queue(A11yAction::SetFocus)
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let root = self.tree_guard().root;
        let provider = NodeProvider {
            tree: Arc::clone(&self.tree),
            pending: Arc::clone(&self.pending),
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            node: root,
        };
        let root_provider: IRawElementProviderFragmentRoot = provider.into();
        Ok(root_provider)
    }
}

#[allow(non_snake_case)]
impl IRawElementProviderFragmentRoot_Impl for NodeProvider_Impl {
    fn ElementProviderFromPoint(
        &self,
        x: f64,
        y: f64,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let hit = self.tree_guard().hit_test(x as f32, y as f32);
        self.fragment_at(hit)
    }

    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        let focused = self.tree_guard().focused();
        self.fragment_at(focused)
    }
}

#[allow(non_snake_case)]
impl IInvokeProvider_Impl for NodeProvider_Impl {
    fn Invoke(&self) -> windows::core::Result<()> {
        self.queue(A11yAction::Invoke)
    }
}

#[allow(non_snake_case)]
impl IToggleProvider_Impl for NodeProvider_Impl {
    fn Toggle(&self) -> windows::core::Result<()> {
        self.queue(A11yAction::Toggle)
    }

    fn ToggleState(&self) -> windows::core::Result<ToggleState> {
        let node = self
            .node_snapshot()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        Ok(match node.state.checked {
            Some(true) => ToggleState_On,
            Some(false) => ToggleState_Off,
            None => ToggleState_Indeterminate,
        })
    }
}

#[allow(non_snake_case)]
impl IExpandCollapseProvider_Impl for NodeProvider_Impl {
    fn Expand(&self) -> windows::core::Result<()> {
        self.queue(A11yAction::Expand)
    }

    fn Collapse(&self) -> windows::core::Result<()> {
        self.queue(A11yAction::Collapse)
    }

    fn ExpandCollapseState(&self) -> windows::core::Result<ExpandCollapseState> {
        let node = self
            .node_snapshot()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        Ok(match node.state.expanded {
            Some(true) => ExpandCollapseState_Expanded,
            Some(false) => ExpandCollapseState_Collapsed,
            None => ExpandCollapseState_LeafNode,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> A11yTree {
        let mut tree = A11yTree::with_root(A11yRole::Pane, "Norlith Cleaner");
        let root = tree.root;
        let panel = tree.add_child(
            root,
            page_node("panel", "Overview", A11yBounds::new(0.0, 0.0, 300.0, 200.0)),
        );
        tree.add_child(
            panel,
            button_node(
                "clean",
                "Clean memory",
                A11yBounds::new(10.0, 20.0, 120.0, 32.0),
            ),
        );
        tree.add_child(
            panel,
            toggle_node(
                "quiet",
                "Quiet mode",
                false,
                A11yBounds::new(150.0, 20.0, 80.0, 24.0),
            ),
        );
        tree.add_child(
            root,
            search_field_node(
                "search",
                "Search",
                "",
                A11yBounds::new(200.0, 150.0, 90.0, 24.0),
            ),
        );
        tree.rebuild_focus_order();
        tree
    }

    #[test]
    fn roles_map_names_and_uia_control_types() {
        assert_eq!(A11yRole::Button.as_str(), "button");
        assert_eq!(A11yRole::Button.control_type_id(), 50000);
        assert_eq!(A11yRole::Link.control_type_id(), 50005);
        assert_eq!(A11yRole::Tab.control_type_id(), 50018);
        assert_eq!(A11yRole::TabItem.control_type_id(), 50019);
        assert_eq!(A11yRole::Toggle.control_type_id(), 50000);
        assert_eq!(A11yRole::CheckBox.control_type_id(), 50002);
        assert_eq!(A11yRole::Slider.control_type_id(), 50015);
        assert_eq!(A11yRole::ScrollBar.control_type_id(), 50014);
        assert_eq!(A11yRole::List.control_type_id(), 50008);
        assert_eq!(A11yRole::ListItem.control_type_id(), 50007);
        assert_eq!(A11yRole::Edit.control_type_id(), 50004);
        assert_eq!(A11yRole::Text.control_type_id(), 50020);
        assert_eq!(A11yRole::Pane.control_type_id(), 50033);
        assert_eq!(A11yRole::Group.control_type_id(), 50026);
        assert_eq!(A11yRole::Dialog.as_str(), "dialog");
        assert_eq!(A11yRole::Dialog.control_type_id(), 50032);
        assert_eq!(A11yRole::Chart.control_type_id(), 50006);
        assert_eq!(A11yRole::Status.control_type_id(), 50017);
        assert_eq!(A11yRole::Sidebar.control_type_id(), 50033);
    }

    #[test]
    fn action_names_and_uia_patterns() {
        assert_eq!(A11yAction::Invoke.as_str(), "invoke");
        assert_eq!(A11yAction::Invoke.uia_pattern_id(), Some(10000));
        assert_eq!(A11yAction::Toggle.uia_pattern_id(), Some(10015));
        assert_eq!(A11yAction::Expand.uia_pattern_id(), Some(10005));
        assert_eq!(A11yAction::Collapse.uia_pattern_id(), Some(10005));
        assert_eq!(A11yAction::Select.uia_pattern_id(), Some(10010));
        assert_eq!(A11yAction::SetFocus.as_str(), "set-focus");
        assert_eq!(A11yAction::SetFocus.uia_pattern_id(), None);
        assert_eq!(A11yAction::Scroll.as_str(), "scroll");
        assert_eq!(A11yAction::Scroll.uia_pattern_id(), None);
    }

    #[test]
    fn constructors_set_roles_actions_and_states() {
        let bounds = A11yBounds::new(0.0, 0.0, 120.0, 40.0);
        let shell = shell_node("shell", "Norlith Cleaner", bounds);
        assert_eq!(shell.role, A11yRole::Pane);
        assert!(!shell.state.focusable);

        let sidebar = sidebar_node("sidebar", "Navigation", bounds);
        assert_eq!(sidebar.role, A11yRole::Sidebar);

        let topbar = topbar_node("topbar", "Toolbar", bounds);
        assert_eq!(topbar.role, A11yRole::Pane);

        let page = page_node("page", "Overview", bounds);
        assert_eq!(page.role, A11yRole::Pane);

        let search = search_field_node("search", "Search", "clean", bounds);
        assert_eq!(search.role, A11yRole::Edit);
        assert_eq!(search.value.as_deref(), Some("clean"));
        assert!(search.actions.contains(&A11yAction::SetFocus));

        let result = search_result_node("result", "Settings", bounds);
        assert_eq!(result.role, A11yRole::ListItem);
        assert!(result.actions.contains(&A11yAction::Select));
        assert!(result.actions.contains(&A11yAction::Invoke));

        let dialog = dialog_node("dialog", "Confirm cleanup", bounds);
        assert_eq!(dialog.role, A11yRole::Dialog);
        assert!(!dialog.state.focusable);

        let button = button_node("ok", "OK", bounds);
        assert_eq!(button.role, A11yRole::Button);
        assert!(button.actions.contains(&A11yAction::Invoke));

        let toggle = toggle_node("quiet", "Quiet mode", true, bounds);
        assert_eq!(toggle.role, A11yRole::Toggle);
        assert_eq!(toggle.state.checked, Some(true));
        assert!(toggle.actions.contains(&A11yAction::Toggle));

        let card = card_node("card", "Memory", bounds);
        assert_eq!(card.role, A11yRole::Group);

        let chart = chart_node("chart", "Memory history", bounds);
        assert_eq!(chart.role, A11yRole::Chart);
        assert!(chart.state.read_only);
        assert!(!chart.state.focusable);
    }

    #[test]
    fn tree_links_children_and_builds_focus_order() {
        let tree = sample_tree();
        assert_eq!(tree.root, 0);
        let panel = tree.find("panel").unwrap();
        let root = tree.root;
        let clean = tree.find("clean").unwrap();
        let quiet = tree.find("quiet").unwrap();
        let search = tree.find("search").unwrap();
        assert_eq!(tree.nodes[root].children, vec![panel, search]);
        assert_eq!(tree.nodes[panel].children, vec![clean, quiet]);
        assert_eq!(tree.parent_of(clean), Some(panel));
        assert_eq!(tree.parent_of(panel), Some(root));
        assert_eq!(tree.first_child(root), Some(panel));
        assert_eq!(tree.last_child(root), Some(search));
        assert_eq!(tree.sibling(panel, 1), Some(search));
        assert_eq!(tree.sibling(panel, -1), None);
        assert_eq!(tree.sibling(clean, 1), Some(quiet));
        assert_eq!(tree.sibling(root, 1), None);

        let ids: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert_eq!(ids, vec!["clean", "quiet", "search"]);
        assert!(tree
            .focus_order
            .iter()
            .all(|&index| tree.nodes[index].state.focusable));
    }

    #[test]
    fn focus_sync_updates_and_clears_focus() {
        let mut tree = sample_tree();
        let clean = tree.find("clean").unwrap();
        let search = tree.find("search").unwrap();
        assert!(tree.set_focus(Some(clean)));
        assert_eq!(tree.focused(), Some(clean));
        assert_eq!(tree.sync_from_focus(Some("search")), Some(search));
        assert_eq!(tree.focused(), Some(search));
        assert_eq!(tree.sync_from_focus(None), None);
        assert_eq!(tree.focused(), None);
        assert!(tree.set_focus(Some(clean)));
        assert_eq!(tree.sync_from_focus(Some("missing")), None);
        assert_eq!(tree.focused(), None);
        assert!(!tree.set_focus(Some(99)));
    }

    #[test]
    fn bounds_and_state_updates_by_id() {
        let mut tree = sample_tree();
        let bounds = A11yBounds::new(4.0, 5.0, 60.0, 20.0);
        assert!(tree.set_bounds_by_id("clean", bounds));
        assert_eq!(tree.node_by_id("clean").unwrap().bounds, bounds);
        assert!(!tree.set_bounds_by_id("missing", bounds));

        assert!(tree.update_state_by_id("quiet", |state| {
            state.checked = Some(true);
            state.expanded = Some(true);
            state.selected = Some(true);
            state.busy = true;
            state.enabled = false;
        }));
        let quiet = tree.node_by_id("quiet").unwrap();
        assert_eq!(quiet.state.checked, Some(true));
        assert_eq!(quiet.state.expanded, Some(true));
        assert_eq!(quiet.state.selected, Some(true));
        assert!(quiet.state.busy);
        assert!(!quiet.state.enabled);
        let summary = tree.node_summary(tree.find("quiet").unwrap()).unwrap();
        assert!(summary.contains("disabled,focusable,checked,expanded,selected,busy"));
        assert!(summary.contains("toggle,set-focus"));
        assert!(!tree.update_state_by_id("missing", |state| state.busy = true));
    }

    #[test]
    fn hit_test_returns_topmost_visible_node() {
        let mut tree = sample_tree();
        let clean = tree.find("clean").unwrap();
        let panel = tree.find("panel").unwrap();
        let search = tree.find("search").unwrap();
        assert_eq!(tree.hit_test(20.0, 25.0), Some(clean));
        assert_eq!(tree.hit_test(210.0, 160.0), Some(search));
        assert_eq!(tree.hit_test(280.0, 120.0), Some(panel));
        assert_eq!(tree.hit_test(-1.0, -1.0), None);
        assert!(tree.update_state(clean, |state| state.offscreen = true));
        assert_eq!(tree.hit_test(20.0, 25.0), Some(panel));
        assert!(!A11yBounds::new(0.0, 0.0, 0.0, 10.0).contains(0.0, 0.0));
        assert_eq!(A11yBounds::new(1.0, 2.0, 3.0, 4.0).right(), 4.0);
        assert_eq!(A11yBounds::new(1.0, 2.0, 3.0, 4.0).bottom(), 6.0);
    }

    #[test]
    fn summary_lines_include_all_fields() {
        let mut tree = sample_tree();
        let clean = tree.find("clean").unwrap();
        assert!(tree.set_focus(Some(clean)));
        let line = tree.node_summary(clean).unwrap();
        assert_eq!(
            line,
            "clean | button | Clean memory | 10.0,20.0,120.0,32.0 | \
             enabled,focusable,focused | invoke,set-focus"
        );
        let root_line = tree.node_summary(tree.root).unwrap();
        assert!(root_line.starts_with("root | pane | Norlith Cleaner |"));
        assert!(root_line.ends_with("| enabled | -"));
        assert!(tree.node_summary(99).is_none());
        assert!(tree.summary().contains(&line));
        assert_eq!(tree.to_string(), tree.summary());
    }

    #[test]
    fn explicit_focus_order_filters_invalid_and_duplicates() {
        let mut tree = sample_tree();
        let clean = tree.find("clean").unwrap();
        let quiet = tree.find("quiet").unwrap();
        tree.set_focus_order([quiet, 99, clean, quiet]);
        let ids: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert_eq!(ids, vec!["quiet", "clean"]);
    }

    #[test]
    fn provider_updates_tree_and_queues_actions() {
        let tree = Arc::new(Mutex::new(sample_tree()));
        let provider = provider_for(Arc::clone(&tree));
        assert_eq!(provider.snapshot().nodes.len(), 5);
        provider.update_tree(|shared| {
            shared.set_bounds_by_id("clean", A11yBounds::new(1.3, 2.0, 30.0, 11.0));
        });
        let snapshot = provider.snapshot();
        assert_eq!(
            snapshot.node_by_id("clean").unwrap().bounds,
            A11yBounds::new(1.3, 2.0, 30.0, 11.0)
        );

        provider.queue_action("clean", A11yAction::Invoke);
        provider.queue_action("quiet", A11yAction::Toggle);
        assert_eq!(provider.pending_action(), Some(A11yAction::Invoke));
        let request = provider.pending_request().unwrap();
        assert_eq!(request.node_id, "quiet");
        assert_eq!(request.action, A11yAction::Toggle);
        assert!(provider.pending_action().is_none());

        provider.queue_action("clean", A11yAction::SetFocus);
        provider.clear_pending();
        assert!(provider.pending_request().is_none());

        let replacement = A11yTree::with_root(A11yRole::Pane, "Replacement");
        provider.replace_tree(replacement);
        assert_eq!(provider.snapshot().nodes.len(), 1);
        assert_eq!(provider.snapshot().nodes[0].name, "Replacement");

        let shared = provider.tree();
        shared
            .lock()
            .unwrap()
            .set_bounds_by_id("root", A11yBounds::new(0.0, 0.0, 5.0, 5.0));
        assert_eq!(
            provider.snapshot().node_by_id("root").unwrap().bounds,
            A11yBounds::new(0.0, 0.0, 5.0, 5.0)
        );
    }

    #[test]
    fn wm_getobject_root_id_matches_low_32_bits() {
        assert!(is_root_object_request(LPARAM(UiaRootObjectId as isize)));
        let zero_extended = (UiaRootObjectId as u32) as usize as isize;
        assert!(is_root_object_request(LPARAM(zero_extended)));
        assert!(!is_root_object_request(LPARAM(-4)));
        assert!(!is_root_object_request(LPARAM(0)));
    }
}
