use std::sync::{Arc, Mutex};

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};

use crate::session::{host_key_question_waiting, prepare_session};
use crate::{ACCENT, GROUND, LINE, MUTED, PANE, TEXT};

const DEFAULT_RATIO: f32 = 0.6;
const MIN_RATIO: f32 = 0.2;
const MAX_RATIO: f32 = 0.8;

#[derive(Clone)]
pub struct OpenSession {
    pub alias: String,
    pub handle: TerminalHandle,
    pub transcript: Arc<Mutex<String>>,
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

impl SplitNode {
    fn id(&self) -> u64 {
        match self {
            Self::Pane { id, .. } | Self::Split { id, .. } => *id,
        }
    }
}

#[derive(Clone, Copy)]
pub struct WorkspaceState {
    pub tree: State<SplitNode>,
    pub focused: State<u64>,
    pub next_id: State<u64>,
    pub session_error: State<Option<String>>,
    pub alt_held: State<bool>,
}

pub fn open_saved_host(alias: &str) -> Result<OpenSession, String> {
    let backend = prepare_session(alias)?;
    let transcript = backend.transcript();
    let handle = TerminalHandle::new(TerminalId::new(), backend, None).map_err(|error| {
        let message = error.to_string();
        if message.contains("ssh client was not found") {
            "The ssh client was not found.".to_string()
        } else {
            "The SSH session could not be started.".to_string()
        }
    })?;
    Ok(OpenSession {
        alias: alias.to_string(),
        handle,
        transcript,
    })
}

pub fn connect_focused(workspace: WorkspaceState, alias: &str) {
    let pane_id = *workspace.focused.read();
    connect_pane(workspace, pane_id, alias);
}

pub fn connect_pane(mut workspace: WorkspaceState, pane_id: u64, alias: &str) {
    match open_saved_host(alias) {
        Ok(session) => {
            workspace.session_error.set(None);
            workspace.focused.set(pane_id);
            workspace.tree.write().set_session(pane_id, Some(session));
        }
        Err(message) => {
            workspace.tree.write().set_session(pane_id, None);
            workspace.session_error.set(Some(message));
        }
    }
}

pub fn drop_host_on_pane(workspace: WorkspaceState, pane_id: u64, alias: &str, place: DropPlace) {
    let empty = workspace.tree.read().session(pane_id).is_none()
        && workspace.tree.read().contains_pane(pane_id);
    if empty {
        connect_pane(workspace, pane_id, alias);
        return;
    }
    if place == DropPlace::Center {
        connect_pane(workspace, pane_id, alias);
        return;
    }
    split_pane_with_host(workspace, pane_id, alias, place);
}

fn split_pane_with_host(
    mut workspace: WorkspaceState,
    pane_id: u64,
    alias: &str,
    place: DropPlace,
) {
    let new_session = match open_saved_host(alias) {
        Ok(session) => session,
        Err(message) => {
            workspace.session_error.set(Some(message));
            return;
        }
    };
    let existing = workspace.tree.read().session(pane_id);
    let split_id = workspace.alloc_id();
    let new_pane_id = workspace.alloc_id();
    let new_first = matches!(place, DropPlace::Left | DropPlace::Top);
    let direction = if matches!(place, DropPlace::Top | DropPlace::Bottom) {
        SplitDirection::Vertical
    } else {
        SplitDirection::Horizontal
    };
    let original = SplitNode::Pane {
        id: pane_id,
        session: existing,
    };
    let created = SplitNode::Pane {
        id: new_pane_id,
        session: Some(new_session),
    };
    let (first, second, ratio) = if new_first {
        (created, original, 1. - DEFAULT_RATIO)
    } else {
        (original, created, DEFAULT_RATIO)
    };
    let replaced = workspace.tree.write().replace_pane(
        pane_id,
        SplitNode::Split {
            id: split_id,
            ratio,
            direction,
            first: Box::new(first),
            second: Box::new(second),
        },
    );
    if replaced {
        workspace.focused.set(new_pane_id);
        workspace.session_error.set(None);
    }
}

pub fn close_session(mut workspace: WorkspaceState, pane_id: u64) {
    workspace.tree.write().set_session(pane_id, None);
    workspace.focused.set(pane_id);
}

pub fn split_pane(mut workspace: WorkspaceState, pane_id: u64) {
    let alias = workspace
        .tree
        .read()
        .session_alias(pane_id)
        .map(str::to_string);
    let Some(alias) = alias else {
        return;
    };
    let empty = *workspace.alt_held.read();
    let new_session = if empty {
        None
    } else {
        match open_saved_host(&alias) {
            Ok(session) => Some(session),
            Err(message) => {
                workspace.session_error.set(Some(message));
                return;
            }
        }
    };
    let existing = workspace.tree.read().session(pane_id);
    let split_id = workspace.alloc_id();
    let new_pane_id = workspace.alloc_id();
    let replaced = workspace.tree.write().replace_pane(
        pane_id,
        SplitNode::Split {
            id: split_id,
            ratio: DEFAULT_RATIO,
            direction: SplitDirection::Horizontal,
            first: Box::new(SplitNode::Pane {
                id: pane_id,
                session: existing,
            }),
            second: Box::new(SplitNode::Pane {
                id: new_pane_id,
                session: new_session,
            }),
        },
    );
    if replaced {
        workspace.focused.set(new_pane_id);
        workspace.session_error.set(None);
    }
}

impl WorkspaceState {
    fn alloc_id(mut self) -> u64 {
        let id = *self.next_id.read();
        self.next_id.set(id + 1);
        id
    }
}

impl SplitNode {
    pub fn any_host_key_changed(&self) -> bool {
        match self {
            Self::Pane { session, .. } => session.as_ref().is_some_and(|session| {
                session
                    .transcript
                    .lock()
                    .map(|text| crate::session::host_key_changed(&text))
                    .unwrap_or(false)
            }),
            Self::Split { first, second, .. } => {
                first.any_host_key_changed() || second.any_host_key_changed()
            }
        }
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

    fn session_alias(&self, pane_id: u64) -> Option<&str> {
        match self {
            Self::Pane { id, session } if *id == pane_id => {
                session.as_ref().map(|session| session.alias.as_str())
            }
            Self::Pane { .. } => None,
            Self::Split { first, second, .. } => first
                .session_alias(pane_id)
                .or_else(|| second.session_alias(pane_id)),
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

pub fn split_workspace(workspace: WorkspaceState) -> impl IntoElement {
    let tree = workspace.tree.read().clone();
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
                    label()
                        .text("Split workspace")
                        .color(TEXT)
                        .font_size(16.)
                        .font_weight(FontWeight::SEMI_BOLD),
                )
                .child(rect().width(Size::fill()).height(Size::px(2.)).background(ACCENT)),
        )
        .child(render_node(&tree, workspace))
}

fn render_node(node: &SplitNode, workspace: WorkspaceState) -> Element {
    match node {
        SplitNode::Pane { id, session } => PaneView {
            id: *id,
            session: session.clone(),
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
                SplitDirection::Horizontal => Direction::Horizontal,
                SplitDirection::Vertical => Direction::Vertical,
            };
            ResizableContainer::new()
                .direction(direction)
                .key(*id)
                .panel(
                    ResizablePanel::new(PanelSize::percent(ratio * 100.))
                        .min_size(MIN_RATIO * 100.)
                        .key(first.id())
                        .child(render_node(first, workspace)),
                )
                .panel(
                    ResizablePanel::new(PanelSize::percent((1. - ratio) * 100.))
                        .min_size(MIN_RATIO * 100.)
                        .key(second.id())
                        .child(render_node(second, workspace)),
                )
                .into_element()
        }
    }
}

#[derive(Clone)]
struct PaneView {
    id: u64,
    session: Option<OpenSession>,
    workspace: WorkspaceState,
}

impl PartialEq for PaneView {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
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
        let mut workspace = self.workspace;
        let mut pane_area = use_state(Area::default);
        let drop_at = use_hook(|| Arc::new(Mutex::new(None::<(f32, f32)>)));
        let title = self
            .session
            .as_ref()
            .map(|session| session.alias.clone())
            .unwrap_or_else(|| "Empty pane".to_string());
        let trust = self.session.as_ref().is_some_and(|session| {
            session
                .transcript
                .lock()
                .map(|text| host_key_question_waiting(&text))
                .unwrap_or(false)
        });
        let mut pane = rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .background(PANE)
            .a11y_role(AccessibilityRole::Group)
            .a11y_alt("Session view")
            .border(
                Border::new()
                    .fill(LINE)
                    .width(1.)
                    .alignment(BorderAlignment::Inner),
            )
            .on_mouse_down(move |_| workspace.focused.set(pane_id));
        if let Some(session) = self.session.clone() {
            let handle = session.handle.clone();
            session_focus.request_focus();
            pane = pane.child(
                rect().expanded().child(
                    Terminal::new(session.handle.clone())
                        .font_family("DejaVu Sans Mono")
                        .a11y_id(session_focus)
                        .a11y_alt("Session view")
                        .on_mouse_down(move |_| {
                            workspace.focused.set(pane_id);
                            session_focus.request_focus();
                        })
                        .on_key_down(move |event: Event<KeyboardEventData>| {
                            let _ = handle.write_key(&event.key, event.modifiers);
                        }),
                ),
            );
        } else {
            pane = pane.child(
                rect()
                    .expanded()
                    .center()
                    .child(label().text("Empty pane").color(MUTED).font_size(14.)),
            );
        }
        if trust {
            let handle = self.session.as_ref().map(|session| session.handle.clone());
            pane = pane.child(
                rect().a11y_alt("Trust host").child(
                    Button::new()
                        .on_press(move |_| {
                            if let Some(handle) = handle.as_ref() {
                                let _ = handle.write(b"yes\n");
                            }
                        })
                        .child(label().text("Trust host").color(TEXT).font_size(14.)),
                ),
            );
        }

        let can_split = self.session.is_some();
        let drop_at_for_drop = drop_at.clone();
        DropZone::new(move |alias: String| {
            let area = pane_area();
            let point = drop_at_for_drop.lock().ok().and_then(|point| *point);
            let (x, y) = point.unwrap_or((area.width() / 2., area.height() / 2.));
            let place = drop_place(x, y, area.width(), area.height());
            drop_host_on_pane(workspace, pane_id, &alias, place);
        })
        .child(
            rect()
                .expanded()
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
                        .horizontal()
                        .width(Size::fill())
                        .height(Size::px(32.))
                        .padding(Gaps::new(0., 8., 0., 8.))
                        .main_align(Alignment::SpaceBetween)
                        .cross_align(Alignment::Center)
                        .background((24, 34, 48))
                        .child(label().text(title).color(TEXT).font_size(14.))
                        .child(if can_split {
                            rect()
                                .horizontal()
                                .child(
                                    Button::new()
                                        .flat()
                                        .on_press(move |_| split_pane(workspace, pane_id))
                                        .child(label().text("Split").color(ACCENT).font_size(12.)),
                                )
                                .child(
                                    Button::new()
                                        .flat()
                                        .on_press(move |_| close_session(workspace, pane_id))
                                        .child(
                                            label()
                                                .text("Close session")
                                                .color(ACCENT)
                                                .font_size(12.),
                                        ),
                                )
                                .into_element()
                        } else {
                            rect().into_element()
                        }),
                )
                .child(pane),
        )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id)
    }
}
