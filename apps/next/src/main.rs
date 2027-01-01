mod hosts;
mod session;
mod split;
mod ssh_edit;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use freya::prelude::*;
use hosts::{HostList, load_host_list};
use split::{WorkspaceState, connect_focused, split_workspace};
use ssh_edit::HostFields;

pub(crate) const GROUND: (u8, u8, u8) = (14, 18, 24);
const SIDE: (u8, u8, u8) = (18, 24, 32);
const CHROME: (u8, u8, u8) = (10, 13, 18);
pub(crate) const PANE: (u8, u8, u8) = (11, 16, 22);
pub(crate) const TEXT: (u8, u8, u8) = (213, 221, 232);
pub(crate) const MUTED: (u8, u8, u8) = (142, 160, 184);
pub(crate) const ACCENT: (u8, u8, u8) = (126, 182, 255);
pub(crate) const LINE: (u8, u8, u8) = (36, 48, 68);
const NARROW_BREAKPOINT: f32 = 900.;

fn next_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .expect("data local directory")
        .join("NoSuckShell Next")
}

#[derive(Clone)]
struct StartupError(Option<String>);

fn main() {
    let dir = next_data_dir();
    let error = match fs::create_dir_all(&dir) {
        Ok(()) => None,
        Err(_) => Some("The NoSuckShell Next data directory could not be created.".to_string()),
    };
    let host_list = load_host_list();

    launch(
        LaunchConfig::new()
            .with_global_context(StartupError(error))
            .with_global_context(host_list)
            .with_window(
                WindowConfig::new(app)
                    .with_title("NoSuckShell Next")
                    .with_app_id("dev.nosuckshell.next")
                    .with_size(1400., 900.)
                    .with_min_size(420., 360.)
                    .with_background(GROUND),
            ),
    );
}

#[derive(Clone, Copy, PartialEq)]
enum EditorPane {
    Workspace,
    Add,
    Edit,
    Raw,
}

#[derive(Clone, Copy)]
struct EditorState {
    pane: State<EditorPane>,
    hosts: State<HostList>,
    action_error: State<Option<String>>,
    alias: State<String>,
    host_name: State<String>,
    user: State<String>,
    port: State<String>,
    identity_file: State<String>,
    proxy_jump: State<String>,
    proxy_command: State<String>,
    raw: State<String>,
    editing_alias: State<String>,
    show_side_panel: State<bool>,
}

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let initial_hosts = GlobalContexts::get().get_context::<HostList>();
    let editor = EditorState {
        pane: use_state(|| EditorPane::Workspace),
        hosts: use_state(|| initial_hosts),
        action_error: use_state(|| None),
        alias: use_state(String::new),
        host_name: use_state(String::new),
        user: use_state(String::new),
        port: use_state(String::new),
        identity_file: use_state(String::new),
        proxy_jump: use_state(String::new),
        proxy_command: use_state(String::new),
        raw: use_state(String::new),
        editing_alias: use_state(String::new),
        show_side_panel: use_state(|| false),
    };
    let workspace = WorkspaceState {
        tree: use_state(|| split::SplitNode::Pane {
            id: 1,
            session: None,
        }),
        focused: use_state(|| 1),
        next_id: use_state(|| 2),
        session_error: use_state(|| None),
        alt_held: use_state(|| false),
    };
    let mut session_tick = use_state(|| 0_u64);
    let _ = session_tick.read();
    use_future(move || async move {
        loop {
            timer(Duration::from_millis(200)).await;
            let next = session_tick.peek().wrapping_add(1);
            session_tick.set(next);
        }
    });

    let body = if narrow {
        let side_visible = *editor.show_side_panel.read();
        rect()
            .expanded()
            .child(narrow_switcher(editor.show_side_panel))
            .child(if side_visible {
                side_panel(editor, workspace).into_element()
            } else {
                workspace_pane(editor, workspace).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(editor, workspace))
            .child(workspace_pane(editor, workspace))
    };

    let startup = GlobalContexts::get().get_context::<StartupError>();
    let hosts = editor.hosts.read();
    let session_message = workspace.session_error.read().clone();
    let changed = workspace
        .tree
        .read()
        .any_host_key_changed()
        .then(|| "The host key has changed.".to_string());
    let error = startup
        .0
        .or(editor.action_error.read().clone())
        .or(hosts.error.clone())
        .or(session_message)
        .or(changed);

    let mut alt_held = workspace.alt_held;
    rect()
        .expanded()
        .content(Content::Flex)
        .background(GROUND)
        .color(TEXT)
        .on_global_key_down(move |event: Event<KeyboardEventData>| {
            if matches!(event.key, Key::Named(NamedKey::Alt | NamedKey::AltGraph)) {
                alt_held.set(true);
            }
        })
        .on_global_key_up(move |event: Event<KeyboardEventData>| {
            if matches!(event.key, Key::Named(NamedKey::Alt | NamedKey::AltGraph)) {
                alt_held.set(false);
            }
        })
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .child(body),
        )
        .child(error_bar(error))
}

fn error_bar(message: Option<String>) -> impl IntoElement {
    let Some(message) = message else {
        return rect().into_element();
    };
    rect()
        .width(Size::fill())
        .height(Size::px(36.))
        .padding(Gaps::new(8., 10., 8., 10.))
        .background((58, 24, 32))
        .a11y_role(AccessibilityRole::Alert)
        .a11y_alt(message.clone())
        .child(label().text(message).color((255, 208, 212)).font_size(14.))
        .into_element()
}

fn narrow_switcher(mut show_side_panel: State<bool>) -> impl IntoElement {
    let side_visible = *show_side_panel.read();
    rect()
        .horizontal()
        .width(Size::fill())
        .height(Size::px(36.))
        .background(CHROME)
        .child(
            Button::new()
                .flat()
                .on_press(move |_| show_side_panel.set(true))
                .child(
                    label()
                        .text("Hosts")
                        .color(if side_visible { ACCENT } else { MUTED })
                        .font_size(14.),
                ),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| show_side_panel.set(false))
                .child(
                    label()
                        .text("Workspace")
                        .color(if side_visible { MUTED } else { ACCENT })
                        .font_size(14.),
                ),
        )
}

fn side_panel(editor: EditorState, workspace: WorkspaceState) -> impl IntoElement {
    rect()
        .width(Size::px(292.))
        .height(Size::fill())
        .background(SIDE)
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt("Side panel")
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(8., 10., 8., 10.))
                .main_align(Alignment::SpaceBetween)
                .cross_align(Alignment::Center)
                .background(CHROME)
                .child(label().text("Side panel").color(TEXT).font_size(16.))
                .child(
                    Button::new().flat().child(
                        label()
                            .text("Pinned")
                            .color(ACCENT)
                            .font_size(18.)
                            .font_weight(FontWeight::SEMI_BOLD),
                    ),
                ),
        )
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(8., 10., 4., 10.))
                .main_align(Alignment::SpaceBetween)
                .cross_align(Alignment::Center)
                .child(label().text("Hosts").color(MUTED).font_size(12.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_add(editor))
                        .child(label().text("Add host").color(ACCENT).font_size(12.)),
                ),
        )
        .child(
            rect().padding(Gaps::new(0., 10., 8., 10.)).child(
                Button::new()
                    .flat()
                    .on_press(move |_| open_raw(editor))
                    .child(label().text("Edit SSH config").color(ACCENT).font_size(12.)),
            ),
        )
        .child(host_rows(editor, workspace))
}

fn host_rows(editor: EditorState, workspace: WorkspaceState) -> impl IntoElement {
    let list = editor.hosts.read().clone();
    let mut rows = rect()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 8., 10.))
        .a11y_role(AccessibilityRole::List)
        .a11y_alt("Host list");
    for host in &list.hosts {
        let user = if host.user.is_empty() {
            "—".to_string()
        } else {
            host.user.clone()
        };
        let favorite_state = if host.favorite {
            "favorite"
        } else {
            "not a favorite"
        };
        let row_label = format!(
            "{}, user {}, last use {}, {}",
            host.alias, user, host.last_use, favorite_state
        );
        let alias = host.alias.clone();
        let alias_for_drag = host.alias.clone();
        let alias_for_edit = host.alias.clone();
        let alias_for_delete = host.alias.clone();
        let connect_label = format!("Connect {}", host.alias);
        rows = rows.child(
            DragZone::new(alias_for_drag).child(
                rect()
                    .width(Size::fill())
                    .padding(Gaps::new(6., 0., 8., 0.))
                    .a11y_role(AccessibilityRole::ListItem)
                    .a11y_alt(row_label)
                    .a11y_focusable(true)
                    .child(label().text(host.alias.clone()).color(TEXT).font_size(14.))
                    .child(label().text(user).color(MUTED).font_size(12.))
                    .child(
                        label()
                            .text(format!("Last use {}", host.last_use))
                            .color(MUTED)
                            .font_size(12.),
                    )
                    .child(
                        Button::new().flat().child(
                            label()
                                .text("Favorite")
                                .color(if host.favorite { ACCENT } else { MUTED })
                                .font_size(12.),
                        ),
                    )
                    .child(
                        rect()
                            .horizontal()
                            .child(
                                rect().a11y_alt(connect_label).child(
                                    Button::new()
                                        .flat()
                                        .on_press(move |_| {
                                            connect_saved_host(editor, workspace, &alias);
                                        })
                                        .child(label().text("Connect").color(ACCENT).font_size(12.)),
                                ),
                            )
                            .child(
                                Button::new()
                                    .flat()
                                    .on_press(move |_| {
                                        open_edit(editor, alias_for_edit.clone());
                                    })
                                    .child(label().text("Edit").color(ACCENT).font_size(12.)),
                            )
                            .child(
                                Button::new()
                                    .flat()
                                    .on_press(move |_| {
                                        delete_listed_host(editor, alias_for_delete.clone());
                                    })
                                    .child(label().text("Delete").color(ACCENT).font_size(12.)),
                            ),
                    ),
            ),
        );
    }
    rows
}

fn connect_saved_host(mut editor: EditorState, workspace: WorkspaceState, alias: &str) {
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    connect_focused(workspace, alias);
}

fn workspace_pane(editor: EditorState, workspace: WorkspaceState) -> impl IntoElement {
    match *editor.pane.read() {
        EditorPane::Workspace => split_workspace(workspace).into_element(),
        EditorPane::Add | EditorPane::Edit => host_form(editor).into_element(),
        EditorPane::Raw => raw_editor(editor).into_element(),
    }
}

fn host_form(editor: EditorState) -> impl IntoElement {
    let adding = *editor.pane.read() == EditorPane::Add;
    let title = if adding { "Add host" } else { "Edit host" };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Host alias", editor.alias, adding))
        .child(form_field("HostName", editor.host_name, true))
        .child(form_field("User", editor.user, true))
        .child(form_field("Port", editor.port, true))
        .child(form_field("IdentityFile", editor.identity_file, true))
        .child(form_field("ProxyJump", editor.proxy_jump, true))
        .child(form_field("ProxyCommand", editor.proxy_command, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_form(editor))
                        .child(label().text("Save host").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| close_editor(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn form_field(name: &'static str, value: State<String>, enabled: bool) -> impl IntoElement {
    rect()
        .width(Size::fill())
        .padding(Gaps::new(8., 0., 0., 0.))
        .child(label().text(name).color(MUTED).font_size(12.))
        .child(
            Input::new(value)
                .placeholder(name)
                .enabled(enabled)
                .width(Size::fill()),
        )
}

fn raw_editor(editor: EditorState) -> impl IntoElement {
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .main_align(Alignment::SpaceBetween)
                .cross_align(Alignment::Center)
                .child(label().text("SSH config").color(TEXT).font_size(18.))
                .child(
                    rect()
                        .horizontal()
                        .child(
                            Button::new()
                                .on_press(move |_| save_raw_editor(editor))
                                .child(label().text("Save SSH config").color(TEXT).font_size(14.)),
                        )
                        .child(
                            Button::new()
                                .flat()
                                .on_press(move |_| close_editor(editor))
                                .child(label().text("Cancel").color(MUTED).font_size(14.)),
                        ),
                ),
        )
        .child(
            Input::new(editor.raw)
                .placeholder("SSH config")
                .multiline(true)
                .width(Size::fill())
                .height(Size::flex(1.)),
        )
}

fn open_add(mut editor: EditorState) {
    editor.alias.set(String::new());
    editor.host_name.set(String::new());
    editor.user.set(String::new());
    editor.port.set(String::new());
    editor.identity_file.set(String::new());
    editor.proxy_jump.set(String::new());
    editor.proxy_command.set(String::new());
    editor.editing_alias.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::Add);
    editor.show_side_panel.set(false);
}

fn open_edit(mut editor: EditorState, alias: String) {
    match hosts::load_fields(&alias) {
        Ok(fields) => {
            editor.alias.set(fields.alias);
            editor.host_name.set(fields.host_name);
            editor.user.set(fields.user);
            editor.port.set(fields.port);
            editor.identity_file.set(fields.identity_file);
            editor.proxy_jump.set(fields.proxy_jump);
            editor.proxy_command.set(fields.proxy_command);
            editor.editing_alias.set(alias);
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Edit);
            editor.show_side_panel.set(false);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn open_raw(mut editor: EditorState) {
    match hosts::load_raw() {
        Ok(content) => {
            editor.raw.set(content);
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Raw);
            editor.show_side_panel.set(false);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn save_form(editor: EditorState) {
    let fields = HostFields {
        alias: editor.alias.read().clone(),
        host_name: editor.host_name.read().clone(),
        user: editor.user.read().clone(),
        port: editor.port.read().clone(),
        identity_file: editor.identity_file.read().clone(),
        proxy_jump: editor.proxy_jump.read().clone(),
        proxy_command: editor.proxy_command.read().clone(),
    };
    let result = if *editor.pane.read() == EditorPane::Add {
        hosts::add_host(&fields)
    } else {
        hosts::save_fields(&editor.editing_alias.read(), &fields)
    };
    finish_write(editor, result);
}

fn save_raw_editor(editor: EditorState) {
    let content = editor.raw.read().clone();
    finish_write(editor, hosts::save_raw(&content));
}

fn delete_listed_host(editor: EditorState, alias: String) {
    finish_write(editor, hosts::remove_host(&alias));
}

fn close_editor(mut editor: EditorState) {
    editor.pane.set(EditorPane::Workspace);
    editor.action_error.set(None);
}

fn finish_write(mut editor: EditorState, result: Result<(), String>) {
    match result {
        Ok(()) => {
            editor.hosts.set(load_host_list());
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Workspace);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}
