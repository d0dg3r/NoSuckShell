use std::sync::{Arc, Mutex};

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};

use crate::broadcast::{self, Broadcast, use_broadcast};
use crate::identity;
use crate::proxmux_api::InventoryItem;
use crate::proxmux_console::ConsoleBackend;
use crate::proxmux_store::StoredCluster;
use crate::session::{
    QuickConnectTarget, SessionBackend, host_key_changed, host_key_question_waiting,
    prepare_local_session, prepare_quick_session, prepare_session,
};
use crate::{ACCENT, GROUND, LINE, MUTED, PANE, TEXT, WindowState, now_secs, persist_metadata};

const DEFAULT_RATIO: f32 = 0.6;
const MIN_RATIO: f32 = 0.2;
const MAX_RATIO: f32 = 0.8;
const STACKED_HEADER_WIDTH: f32 = 340.;

/// What a session was started from. A split starts the same source again.
#[derive(Clone)]
pub enum SessionSource {
    Saved(String),
    Quick(QuickConnectTarget),
    Local,
    Console {
        cluster: StoredCluster,
        http_proxy_url: String,
        item: InventoryItem,
    },
}

impl SessionSource {
    fn title(&self) -> String {
        match self {
            Self::Saved(alias) => alias.clone(),
            Self::Quick(target) if target.user.is_empty() => format!("Quick: {}", target.host),
            Self::Quick(target) => format!("Quick: {}@{}", target.user, target.host),
            Self::Local => "Local session".to_string(),
            Self::Console { item, .. } if item.kind == "Node" => format!("{} shell", item.name),
            Self::Console { item, .. } => format!("{} console", item.name),
        }
    }

    fn open(self) -> Result<OpenSession, String> {
        let (handle, transcript) = match &self {
            Self::Saved(alias) => start_backend(prepare_session(alias)?, SSH_FAILED)?,
            Self::Quick(target) => {
                start_backend(prepare_quick_session(target.clone())?, SSH_FAILED)?
            }
            Self::Local => start_backend(
                prepare_local_session()?,
                "The local shell could not be started.",
            )?,
            Self::Console {
                cluster,
                http_proxy_url,
                item,
            } => {
                let backend =
                    ConsoleBackend::new(cluster.clone(), http_proxy_url.clone(), item.clone());
                let handle = TerminalHandle::new(TerminalId::new(), backend, None)
                    .map_err(|_| "The console could not be opened.".to_string())?;
                (handle, Default::default())
            }
        };
        Ok(OpenSession {
            source: self,
            handle,
            transcript,
        })
    }
}

const SSH_FAILED: &str = "The SSH session could not be started.";

fn start_backend(
    backend: SessionBackend,
    failed: &str,
) -> Result<(TerminalHandle, Arc<Mutex<String>>), String> {
    let transcript = backend.transcript();
    let handle = TerminalHandle::new(TerminalId::new(), backend, None).map_err(|error| {
        if error.to_string().contains("ssh client was not found") {
            "The ssh client was not found.".to_string()
        } else {
            failed.to_string()
        }
    })?;
    Ok((handle, transcript))
}

#[derive(Clone)]
pub struct OpenSession {
    source: SessionSource,
    pub handle: TerminalHandle,
    transcript: Arc<Mutex<String>>,
}

impl OpenSession {
    pub fn title(&self) -> String {
        self.source.title()
    }

    fn transcript_matches(&self, check: fn(&str) -> bool) -> bool {
        self.transcript
            .lock()
            .map(|text| check(&text))
            .unwrap_or(false)
    }
}

#[derive(Clone)]
pub enum SplitNode {
    Pane {
        id: u64,
        session: Option<OpenSession>,
    },
    Split {
        id: u64,
        ratio: f32,
        direction: SplitDirection,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub enum SplitDirection {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, PartialEq)]
pub enum DropPlace {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

pub fn drop_place(x: f32, y: f32, width: f32, height: f32) -> DropPlace {
    if width <= 0. || height <= 0. {
        return DropPlace::Center;
    }
    let margin_x = (width * 0.2).max(28.);
    let margin_y = (height * 0.2).max(28.);
    let left = x;
    let right = width - x;
    let top = y;
    let bottom = height - y;
    let nearest = left.min(right).min(top).min(bottom);
    if nearest > margin_x.min(margin_y) && left > margin_x && right > margin_x && top > margin_y && bottom > margin_y
    {
        return DropPlace::Center;
    }
    if nearest == left && left <= margin_x {
        DropPlace::Left
    } else if nearest == right && right <= margin_x {
        DropPlace::Right
    } else if nearest == top && top <= margin_y {
        DropPlace::Top
    } else if nearest == bottom && bottom <= margin_y {
        DropPlace::Bottom
    } else {
        DropPlace::Center
    }
}

#[derive(Clone, Copy)]
pub struct WorkspaceState {
    pub window: WindowState,
    pub tree: State<SplitNode>,
    pub session_error: State<Option<String>>,
    pub alt_held: State<bool>,
    pub broadcast: Broadcast,
    focused: State<u64>,
    next_id: State<u64>,
    new_split_ratio: State<f32>,
    // Changes when a control gives the keyboard back to the focused pane.
    focus_request: State<u64>,
}

pub fn use_workspace(window: WindowState) -> WorkspaceState {
    WorkspaceState {
        window,
        tree: use_state(|| SplitNode::Pane {
            id: 1,
            session: None,
        }),
        session_error: use_state(|| None),
        alt_held: use_state(|| false),
        broadcast: use_broadcast(),
        focused: use_state(|| 1),
        next_id: use_state(|| 2),
        new_split_ratio: use_state(|| DEFAULT_RATIO),
        focus_request: use_state(|| 0),
    }
}

impl WorkspaceState {
    fn alloc_id(mut self) -> u64 {
        let id = *self.next_id.peek();
        self.next_id.set(id + 1);
        id
    }

    fn focus(mut self, pane_id: u64) {
        self.focused.set(pane_id);
        let next = self.focus_request.peek().wrapping_add(1);
        self.focus_request.set(next);
    }

    pub fn refocus(self) {
        let pane_id = *self.focused.peek();
        self.focus(pane_id);
    }

    pub fn sessions(self) -> Vec<OpenSession> {
        self.tree.read().sessions().into_iter().cloned().collect()
    }

    /// A session that left the workspace is no broadcast target any longer.
    fn forget_closed_targets(self) {
        let open: Vec<_> = self
            .tree
            .peek()
            .sessions()
            .iter()
            .map(|session| session.handle.id())
            .collect();
        self.broadcast.keep_open(&open);
    }

    /// Start a session. A failure is shown and leaves every pane as it is.
    fn open(mut self, source: SessionSource) -> Option<OpenSession> {
        match source.open() {
            Ok(session) => {
                let mut notice = None;
                if let SessionSource::Saved(alias) = &session.source {
                    notice = identity::resolve_session(alias)
                        .ok()
                        .and_then(|overrides| overrides.missing_link);
                    persist_metadata(self.window, |store| {
                        store.host_mut(alias).last_used_at = Some(now_secs());
                    });
                }
                self.session_error.set(notice);
                Some(session)
            }
            Err(message) => {
                self.session_error.set(Some(message));
                None
            }
        }
    }

    pub fn open_in_focused(self, source: SessionSource) -> bool {
        let pane_id = *self.focused.peek();
        self.open_in_pane(pane_id, source)
    }

    fn open_in_pane(mut self, pane_id: u64, source: SessionSource) -> bool {
        let Some(session) = self.open(source) else {
            return false;
        };
        self.tree.write().set_session(pane_id, Some(session));
        self.forget_closed_targets();
        self.focus(pane_id);
        true
    }

    fn drop_host(self, pane_id: u64, alias: String, place: DropPlace) {
        let source = SessionSource::Saved(alias);
        let empty = self.tree.peek().session(pane_id).is_none();
        if empty || place == DropPlace::Center {
            self.open_in_pane(pane_id, source);
        } else if let Some(session) = self.open(source) {
            self.split(pane_id, place, Some(session));
        }
    }

    /// Duplicate the session into a new pane. Alt leaves the new pane empty.
    fn split_pane(self, pane_id: u64) {
        let Some(existing) = self.tree.peek().session(pane_id) else {
            return;
        };
        let session = if *self.alt_held.peek() {
            None
        } else {
            let Some(session) = self.open(existing.source) else {
                return;
            };
            Some(session)
        };
        self.split(pane_id, DropPlace::Right, session);
    }

    fn split(mut self, pane_id: u64, place: DropPlace, session: Option<OpenSession>) {
        let split_id = self.alloc_id();
        let new_pane_id = self.alloc_id();
        let ratio = *self.new_split_ratio.peek();
        let existing = SplitNode::Pane {
            id: pane_id,
            session: self.tree.peek().session(pane_id),
        };
        let created = SplitNode::Pane {
            id: new_pane_id,
            session,
        };
        let direction = if matches!(place, DropPlace::Top | DropPlace::Bottom) {
            SplitDirection::Vertical
        } else {
            SplitDirection::Horizontal
        };
        // The pane that was there keeps the larger share.
        let (first, second, ratio) = if matches!(place, DropPlace::Left | DropPlace::Top) {
            (created, existing, 1. - ratio)
        } else {
            (existing, created, ratio)
        };
        self.tree.write().replace_pane(
            pane_id,
            SplitNode::Split {
                id: split_id,
                ratio,
                direction,
                first: Box::new(first),
                second: Box::new(second),
            },
        );
        self.focus(new_pane_id);
    }

    fn close_session(mut self, pane_id: u64) {
        self.tree.write().set_session(pane_id, None);
        self.forget_closed_targets();
        self.focus(pane_id);
    }

    /// Remove a pane and its session. The last pane stays, without its session.
    fn close_pane(mut self, pane_id: u64) {
        if !self.tree.write().remove_pane(pane_id) {
            self.close_session(pane_id);
            return;
        }
        self.forget_closed_targets();
        let focused = *self.focused.peek();
        let next = if self.tree.peek().contains_pane(focused) {
            focused
        } else {
            self.tree.peek().first_pane()
        };
        self.focus(next);
    }

    fn cycle_new_split_ratio(mut self) {
        let next = match *self.new_split_ratio.peek() {
            ratio if ratio < 0.55 => 0.6,
            ratio if ratio < 0.65 => 0.7,
            _ => 0.5,
        };
        self.new_split_ratio.set(next);
        self.refocus();
    }
}

impl SplitNode {
    fn sessions(&self) -> Vec<&OpenSession> {
        match self {
            Self::Pane { session, .. } => session.iter().collect(),
            Self::Split { first, second, .. } => {
                let mut sessions = first.sessions();
                sessions.extend(second.sessions());
                sessions
            }
        }
    }

    pub fn any_host_key_changed(&self) -> bool {
        self.sessions()
            .iter()
            .any(|session| session.transcript_matches(host_key_changed))
    }

    pub fn saved_aliases(&self) -> Vec<String> {
        self.sessions()
            .iter()
            .filter_map(|session| match &session.source {
                SessionSource::Saved(alias) => Some(alias.clone()),
                _ => None,
            })
            .collect()
    }

    fn first_pane(&self) -> u64 {
        match self {
            Self::Pane { id, .. } => *id,
            Self::Split { first, .. } => first.first_pane(),
        }
    }

    /// Put the sibling in the place of the split. False for the last pane.
    fn remove_pane(&mut self, pane_id: u64) -> bool {
        let Self::Split { first, second, .. } = self else {
            return false;
        };
        let keep = match (first.as_ref(), second.as_ref()) {
            (Self::Pane { id, .. }, _) if *id == pane_id => second.as_ref().clone(),
            (_, Self::Pane { id, .. }) if *id == pane_id => first.as_ref().clone(),
            _ => return first.remove_pane(pane_id) || second.remove_pane(pane_id),
        };
        *self = keep;
        true
    }

    fn session(&self, pane_id: u64) -> Option<OpenSession> {
        match self {
            Self::Pane { id, session } if *id == pane_id => session.clone(),
            Self::Pane { .. } => None,
            Self::Split { first, second, .. } => {
                first.session(pane_id).or_else(|| second.session(pane_id))
            }
        }
    }

    fn set_session(&mut self, pane_id: u64, session: Option<OpenSession>) -> bool {
        match self {
            Self::Pane { id, session: slot } if *id == pane_id => {
                *slot = session;
                true
            }
            Self::Pane { .. } => false,
            Self::Split { first, second, .. } => {
                first.set_session(pane_id, session.clone()) || second.set_session(pane_id, session)
            }
        }
    }

    fn replace_pane(&mut self, pane_id: u64, replacement: SplitNode) -> bool {
        match self {
            Self::Pane { id, .. } if *id == pane_id => {
                *self = replacement;
                true
            }
            Self::Pane { .. } => false,
            Self::Split { first, second, .. } => {
                if first.as_ref().contains_pane(pane_id) {
                    first.replace_pane(pane_id, replacement)
                } else {
                    second.replace_pane(pane_id, replacement)
                }
            }
        }
    }

    fn contains_pane(&self, pane_id: u64) -> bool {
        match self {
            Self::Pane { id, .. } => *id == pane_id,
            Self::Split { first, second, .. } => {
                first.contains_pane(pane_id) || second.contains_pane(pane_id)
            }
        }
    }
}

pub fn split_workspace(workspace: WorkspaceState, narrow: bool) -> impl IntoElement {
    let tree = workspace.tree.read().clone();
    let percent = (*workspace.new_split_ratio.read() * 100.).round() as u32;
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt("Split workspace")
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(36.))
                .padding(Gaps::new(0., 10., 0., 10.))
                .main_align(Alignment::Center)
                .cross_align(Alignment::Start)
                .background((24, 34, 48))
                .child(
                    rect()
                        .horizontal()
                        .width(Size::fill())
                        .main_align(Alignment::SpaceBetween)
                        .cross_align(Alignment::Center)
                        .child(
                            label()
                                .text("Split workspace")
                                .color(TEXT)
                                .font_size(16.)
                                .font_weight(FontWeight::SEMI_BOLD),
                        )
                        .child(pane_button(
                            format!("New split {percent}/{}", 100 - percent),
                            move || workspace.cycle_new_split_ratio(),
                        )),
                )
                .child(rect().width(Size::fill()).height(Size::px(2.)).background(ACCENT)),
        )
        .child(render_node(&tree, workspace, narrow))
}

pub fn pane_button(title: impl Into<String>, mut on_press: impl FnMut() + 'static) -> Button {
    Button::new()
        .flat()
        .on_press(move |_| on_press())
        .child(label().text(title.into()).color(ACCENT).font_size(12.).max_lines(1))
}

fn render_node(node: &SplitNode, workspace: WorkspaceState, narrow: bool) -> Element {
    match node {
        SplitNode::Pane { id, session } => PaneView {
            id: *id,
            session: session.clone(),
            trust: session
                .as_ref()
                .is_some_and(|session| session.transcript_matches(host_key_question_waiting)),
            target: session
                .as_ref()
                .filter(|_| workspace.broadcast.is_on())
                .map(|session| workspace.broadcast.is_target(session.handle.id())),
            focus: (*workspace.focused.read() == *id).then(|| *workspace.focus_request.read()),
            workspace,
        }
        .into_element(),
        SplitNode::Split {
            id,
            ratio,
            direction,
            first,
            second,
        } => {
            let ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
            let direction = match direction {
                SplitDirection::Horizontal if !narrow => Direction::Horizontal,
                _ => Direction::Vertical,
            };
            // The panel keys name the side, so a divider keeps its place when a side is split again.
            ResizableContainer::new()
                .direction(direction)
                .key(*id)
                .panel(
                    ResizablePanel::new(PanelSize::percent(ratio * 100.))
                        .min_size(MIN_RATIO * 100.)
                        .key(0)
                        .child(render_node(first, workspace, narrow)),
                )
                .panel(
                    ResizablePanel::new(PanelSize::percent((1. - ratio) * 100.))
                        .min_size(MIN_RATIO * 100.)
                        .key(1)
                        .child(render_node(second, workspace, narrow)),
                )
                .into_element()
        }
    }
}

#[derive(Clone)]
struct PaneView {
    id: u64,
    session: Option<OpenSession>,
    trust: bool,
    /// Whether the session is a broadcast target. None while broadcast is off.
    target: Option<bool>,
    /// The latest focus request while this pane has the focus.
    focus: Option<u64>,
    // State that changes the view comes as a value above. A pane that reads it here can miss a
    // change when the split workspace is drawn at the same time.
    workspace: WorkspaceState,
}

impl PartialEq for PaneView {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.trust == other.trust
            && self.target == other.target
            && self.focus == other.focus
            && match (&self.session, &other.session) {
                (None, None) => true,
                (Some(left), Some(right)) => left.handle == right.handle,
                _ => false,
            }
    }
}

impl Component for PaneView {
    fn render(&self) -> impl IntoElement {
        let session_focus = use_a11y();
        let pane_id = self.id;
        let workspace = self.workspace;
        let mut pane_area = use_state(Area::default);
        let drop_at = use_hook(|| Arc::new(Mutex::new(None::<(f32, f32)>)));
        let title = self
            .session
            .as_ref()
            .map(OpenSession::title)
            .unwrap_or_else(|| "Empty pane".to_string());
        let focus_key = (
            self.focus,
            self.session.as_ref().map(|session| session.handle.clone()),
        );
        use_side_effect_with_deps(&focus_key, move |(focus, session)| {
            if focus.is_some() && session.is_some() {
                // Always send the request. `request_focus` drops it while the move of the focus to
                // a pressed button is still on its way.
                Platform::get().current_window().send(UserEvent::FocusAccessibilityNode(
                    AccessibilityFocusStrategy::Node(session_focus),
                ));
            }
        });
        let mut pane = rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .content(Content::Flex)
            .background(PANE)
            .a11y_role(AccessibilityRole::Group)
            .a11y_alt("Session view")
            .border(
                Border::new()
                    .fill(LINE)
                    .width(1.)
                    .alignment(BorderAlignment::Inner),
            )
            .on_mouse_down(move |_| workspace.focus(pane_id));
        // Above the session, because the session fills the rest of the pane.
        if self.trust {
            let handle = self.session.as_ref().map(|session| session.handle.clone());
            pane = pane.child(
                rect().a11y_alt("Trust host").padding(Gaps::new_all(8.)).child(
                    Button::new()
                        .on_press(move |_| {
                            if let Some(handle) = handle.as_ref() {
                                let _ = handle.write(b"yes\n");
                            }
                            workspace.focus(pane_id);
                        })
                        .child(label().text("Trust host").color(TEXT).font_size(14.)),
                ),
            );
        }
        // The keys keep the two views apart. Freya would otherwise reuse the focused node of a
        // closed session under another id and end the app while a screen reader is active.
        if let Some(session) = self.session.clone() {
            let origin = session.clone();
            pane = pane.child(
                rect().key("session").width(Size::fill()).height(Size::flex(1.)).padding(Gaps::new(12., 0., 0., 12.)).child(
                    Terminal::new(session.handle.clone())
                        .font_family("DejaVu Sans Mono")
                        .a11y_id(session_focus)
                        .a11y_alt("Session view")
                        .on_mouse_down(move |_| workspace.focus(pane_id))
                        .on_key_down(move |event: Event<KeyboardEventData>| {
                            broadcast::send_key(workspace, &origin, &event.key, event.modifiers);
                        }),
                ),
            );
        } else {
            pane = pane.child(
                rect()
                    .key("empty")
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .center()
                    .child(label().text("Empty pane").color(MUTED).font_size(14.)),
            );
        }
        let can_split = self.session.is_some();
        // The title and the controls do not fit side by side in a small pane.
        // While broadcast is on, each session can be chosen as a target in its own pane.
        let target = self
            .target
            .zip(self.session.as_ref().map(|session| session.handle.id()));
        let header_width = STACKED_HEADER_WIDTH + if target.is_some() { 100. } else { 0. };
        let stacked_header = pane_area().width() < header_width;
        let drop_at_for_drop = drop_at.clone();
        DropZone::new(move |alias: String| {
            let area = pane_area();
            let point = drop_at_for_drop.lock().ok().and_then(|point| *point);
            let (x, y) = point.unwrap_or((area.width() / 2., area.height() / 2.));
            let place = drop_place(x, y, area.width(), area.height());
            workspace.drop_host(pane_id, alias, place);
        })
        .child(
            rect()
                .expanded()
                .content(Content::Flex)
                .on_sized(move |event: Event<SizedEventData>| pane_area.set(event.area))
                .on_mouse_up({
                    let drop_at = drop_at.clone();
                    move |event: Event<MouseEventData>| {
                        let location = event.element_location;
                        if let Ok(mut point) = drop_at.lock() {
                            *point = Some((location.x as f32, location.y as f32));
                        }
                    }
                })
                .on_mouse_move({
                    let drop_at = drop_at.clone();
                    move |event: Event<MouseEventData>| {
                        let location = event.element_location;
                        if let Ok(mut point) = drop_at.lock() {
                            *point = Some((location.x as f32, location.y as f32));
                        }
                    }
                })
                .child(
                    rect()
                        .width(Size::fill())
                        .padding(Gaps::new(4., 8., 4., 8.))
                        .overflow(Overflow::Clip)
                        .background((24, 34, 48))
                        .maybe(!stacked_header, |header| {
                            header
                                .horizontal()
                                .main_align(Alignment::SpaceBetween)
                                .cross_align(Alignment::Center)
                        })
                        .child(
                            label()
                                .text(title)
                                .color(TEXT)
                                .font_size(14.)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .child(
                            rect()
                                .horizontal()
                                .content(Content::wrap())
                                .maybe_child(target.map(|(chosen, session)| {
                                    pane_button(
                                        if chosen { "Clear target" } else { "Set target" },
                                        move || {
                                            workspace.broadcast.toggle_target(session);
                                            // Choosing a target does not move the keyboard.
                                            workspace.refocus();
                                        },
                                    )
                                }))
                                .maybe_child(can_split.then(|| {
                                    pane_button("Split", move || workspace.split_pane(pane_id))
                                }))
                                .maybe_child(can_split.then(|| {
                                    pane_button("Close session", move || {
                                        workspace.close_session(pane_id)
                                    })
                                }))
                                .child(pane_button("Close pane", move || {
                                    workspace.close_pane(pane_id)
                                })),
                        ),
                )
                .child(pane),
        )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id)
    }
}
