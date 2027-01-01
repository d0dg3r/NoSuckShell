mod hosts;
mod identity;
mod session;
mod ssh_edit;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hosts::{HostList, load_host_list};
use identity::{IdentityView, load_identity_view};
use session::{host_key_changed, host_key_question_waiting, prepare_session};
use ssh_edit::HostFields;

const GROUND: (u8, u8, u8) = (14, 18, 24);
const SIDE: (u8, u8, u8) = (18, 24, 32);
const CHROME: (u8, u8, u8) = (10, 13, 18);
const PANE: (u8, u8, u8) = (11, 16, 22);
const TEXT: (u8, u8, u8) = (213, 221, 232);
const MUTED: (u8, u8, u8) = (142, 160, 184);
const ACCENT: (u8, u8, u8) = (126, 182, 255);
const LINE: (u8, u8, u8) = (36, 48, 68);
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
    identity::clear_runtime_keys();
    let host_list = load_host_list();
    let identity_view = load_identity_view();

    launch(
        LaunchConfig::new()
            .with_global_context(StartupError(error))
            .with_global_context(host_list)
            .with_global_context(identity_view)
            .with_window(
                WindowConfig::new(app)
                    .with_title("NoSuckShell Next")
                    .with_app_id("dev.nosuckshell.next")
                    .with_size(1400., 900.)
                    .with_min_size(420., 360.)
                    .with_background(GROUND),
            ),
    );
    identity::clear_runtime_keys();
}

#[derive(Clone, Copy, PartialEq)]
enum EditorPane {
    Workspace,
    Add,
    Edit,
    Raw,
    Identity,
    AddUser,
    AddPathKey,
    AddEncryptedKey,
    AddBinding,
    UnlockKey,
    EditUser,
    AddGroup,
    EditGroup,
    AddTag,
    EditTag,
    EditKey,
    EditBinding,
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
    identity: State<IdentityView>,
    user_name: State<String>,
    user_username: State<String>,
    user_host_name: State<String>,
    user_proxy_jump: State<String>,
    key_name: State<String>,
    key_path: State<String>,
    key_private: State<String>,
    key_public: State<String>,
    key_passphrase: State<String>,
    binding_alias: State<String>,
    binding_user: State<String>,
    binding_key: State<String>,
    binding_jump: State<String>,
    binding_command: State<String>,
    unlock_key_name: State<String>,
    editing_id: State<String>,
    group_name: State<String>,
    tag_name: State<String>,
}

#[derive(Clone)]
struct OpenSession {
    alias: String,
    handle: TerminalHandle,
    transcript: Arc<Mutex<String>>,
}

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let initial_hosts = GlobalContexts::get().get_context::<HostList>();
    let initial_identity = GlobalContexts::get().get_context::<IdentityView>();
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
        identity: use_state(|| initial_identity),
        user_name: use_state(String::new),
        user_username: use_state(String::new),
        user_host_name: use_state(String::new),
        user_proxy_jump: use_state(String::new),
        key_name: use_state(String::new),
        key_path: use_state(String::new),
        key_private: use_state(String::new),
        key_public: use_state(String::new),
        key_passphrase: use_state(String::new),
        binding_alias: use_state(String::new),
        binding_user: use_state(String::new),
        binding_key: use_state(String::new),
        binding_jump: use_state(String::new),
        binding_command: use_state(String::new),
        unlock_key_name: use_state(String::new),
        editing_id: use_state(String::new),
        group_name: use_state(String::new),
        tag_name: use_state(String::new),
    };
    let open_session = use_state(|| None::<OpenSession>);
    let session_error = use_state(|| None::<String>);
    let mut session_tick = use_state(|| 0_u64);
    let terminal_id = use_hook(TerminalId::new);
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
                side_panel(editor, open_session, session_error, terminal_id).into_element()
            } else {
                workspace_pane(editor, open_session).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(editor, open_session, session_error, terminal_id))
            .child(workspace_pane(editor, open_session))
    };

    let startup = GlobalContexts::get().get_context::<StartupError>();
    let hosts = editor.hosts.read();
    let session_message = session_error.read().clone();
    let changed = open_session.read().as_ref().and_then(|session| {
        let text = session.transcript.lock().ok()?.clone();
        host_key_changed(&text).then(|| "The host key has changed.".to_string())
    });
    let error = startup
        .0
        .or(editor.action_error.read().clone())
        .or(hosts.error.clone())
        .or(editor.identity.read().error.clone())
        .or(session_message)
        .or(changed);

    rect()
        .expanded()
        .content(Content::Flex)
        .background(GROUND)
        .color(TEXT)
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

fn side_panel(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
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
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(0., 10., 8., 10.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_raw(editor))
                        .child(label().text("Edit SSH config").color(ACCENT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Identity Store").color(ACCENT).font_size(12.)),
                ),
        )
        .child(host_rows(editor, open_session, session_error, terminal_id))
}

fn host_rows(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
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
        let alias_for_edit = host.alias.clone();
        let alias_for_delete = host.alias.clone();
        let connect_label = format!("Connect {}", host.alias);
        rows = rows.child(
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
                                        connect_saved_host(
                                            editor,
                                            open_session,
                                            session_error,
                                            terminal_id,
                                            &alias,
                                        );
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
        );
    }
    rows
}

fn connect_saved_host(
    mut editor: EditorState,
    mut open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
    alias: &str,
) {
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    match open_saved_host(alias, terminal_id) {
        Ok(session) => {
            session_error.set(
                identity::resolve_session(alias)
                    .ok()
                    .and_then(|overrides| overrides.missing_link),
            );
            open_session.set(Some(session));
        }
        Err(message) => {
            open_session.set(None);
            session_error.set(Some(message));
        }
    }
}

fn open_saved_host(alias: &str, terminal_id: TerminalId) -> Result<OpenSession, String> {
    let backend = prepare_session(alias)?;
    let transcript = backend.transcript();
    let handle = TerminalHandle::new(terminal_id, backend, None).map_err(|error| {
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

fn workspace_pane(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
) -> impl IntoElement {
    match *editor.pane.read() {
        EditorPane::Workspace => split_workspace(open_session).into_element(),
        EditorPane::Add | EditorPane::Edit => host_form(editor).into_element(),
        EditorPane::Raw => raw_editor(editor).into_element(),
        EditorPane::Identity => identity_pane(editor).into_element(),
        EditorPane::AddUser | EditorPane::EditUser => user_form(editor).into_element(),
        EditorPane::AddPathKey | EditorPane::EditKey => path_key_form(editor).into_element(),
        EditorPane::AddEncryptedKey => encrypted_key_form(editor).into_element(),
        EditorPane::AddBinding | EditorPane::EditBinding => binding_form(editor).into_element(),
        EditorPane::UnlockKey => unlock_key_form(editor).into_element(),
        EditorPane::AddGroup | EditorPane::EditGroup => group_form(editor).into_element(),
        EditorPane::AddTag | EditorPane::EditTag => tag_form(editor).into_element(),
    }
}

fn split_workspace(open_session: State<Option<OpenSession>>) -> impl IntoElement {
    let session_focus = use_a11y();
    let session = open_session.read().clone();
    let title = session
        .as_ref()
        .map(|session| session.alias.clone())
        .unwrap_or_else(|| "Split workspace".to_string());
    let trust = session.as_ref().is_some_and(|session| {
        session
            .transcript
            .lock()
            .map(|text| host_key_question_waiting(&text))
            .unwrap_or(false)
    });
    let mut pane = rect()
        .expanded()
        .background(PANE)
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt("Session view")
        .border(
            Border::new()
                .fill(LINE)
                .width(1.)
                .alignment(BorderAlignment::Inner),
        );
    if let Some(session) = session.clone() {
        let handle = session.handle.clone();
        session_focus.request_focus();
        pane = pane.child(
            rect().expanded().child(
                Terminal::new(session.handle.clone())
                    .font_family("DejaVu Sans Mono")
                    .a11y_id(session_focus)
                    .a11y_alt("Session view")
                    .on_mouse_down(move |_| session_focus.request_focus())
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        let _ = handle.write_key(&event.key, event.modifiers);
                    }),
            ),
        );
    }
    if trust {
        let handle = session.as_ref().map(|session| session.handle.clone());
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
                        .text(title)
                        .color(TEXT)
                        .font_size(16.)
                        .font_weight(FontWeight::SEMI_BOLD),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(2.))
                        .background(ACCENT),
                ),
        )
        .child(pane)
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

fn identity_pane(editor: EditorState) -> impl IntoElement {
    let view = editor.identity.read().clone();
    let mut pane = rect()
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
                .child(label().text("Identity Store").color(TEXT).font_size(18.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| close_editor(editor))
                        .child(label().text("Close").color(MUTED).font_size(14.)),
                ),
        )
        .child(
            rect().padding(Gaps::new(12., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_user(editor))
                    .child(label().text("Add user").color(TEXT).font_size(14.)),
            ),
        )
        .child(
            rect().padding(Gaps::new(0., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_path_key(editor))
                    .child(label().text("Add path key").color(TEXT).font_size(14.)),
            ),
        )
        .child(
            rect().padding(Gaps::new(0., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_encrypted_key(editor))
                    .child(label().text("Add encrypted key").color(TEXT).font_size(14.)),
            ),
        )
        .child(
            rect().padding(Gaps::new(0., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_binding(editor))
                    .child(label().text("Add host binding").color(TEXT).font_size(14.)),
            ),
        )
        .child(
            rect().padding(Gaps::new(0., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_group(editor))
                    .child(label().text("Add group").color(TEXT).font_size(14.)),
            ),
        )
        .child(
            rect().padding(Gaps::new(0., 0., 8., 0.)).child(
                Button::new()
                    .on_press(move |_| open_add_tag(editor))
                    .child(label().text("Add tag").color(TEXT).font_size(14.)),
            ),
        )
        .child(label().text("Users").color(MUTED).font_size(12.));
    let mut users: Vec<_> = view.store.users.values().cloned().collect();
    users.sort_by(|left, right| left.name.cmp(&right.name));
    for user in users {
        let edit_id = user.id.clone();
        let delete_id = user.id.clone();
        let edit_label = format!("Edit {}", user.name);
        let delete_label = format!("Delete {}", user.name);
        pane = pane.child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(6., 0., 0., 0.))
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_alt(user.name.clone())
                .child(label().text(user.name.clone()).color(TEXT).font_size(14.))
                .child(label().text(user.username).color(MUTED).font_size(12.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_edit_user(editor, edit_id.clone()))
                        .child(label().text(edit_label).color(ACCENT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| delete_named_user(editor, delete_id.clone()))
                        .child(label().text(delete_label).color(ACCENT).font_size(12.)),
                ),
        );
    }
    pane = pane.child(label().text("Keys").color(MUTED).font_size(12.));
    let mut keys: Vec<_> = view.store.keys.values().cloned().collect();
    keys.sort_by(|left, right| left.name().cmp(right.name()));
    for key in keys {
        let name = key.name().to_string();
        let key_id = key.id().to_string();
        let encrypted = matches!(key, identity::SshKeyObject::Encrypted { .. });
        let unlocked = identity::key_is_unlocked(&key_id);
        let detail = match &key {
            identity::SshKeyObject::Path {
                identity_file_path, ..
            } => identity_file_path.clone(),
            identity::SshKeyObject::Encrypted { .. } if unlocked => "Unlocked".to_string(),
            identity::SshKeyObject::Encrypted { .. } => "Encrypted key".to_string(),
        };
        let mut row = rect()
            .width(Size::fill())
            .padding(Gaps::new(6., 0., 0., 0.))
            .a11y_role(AccessibilityRole::ListItem)
            .a11y_alt(name.clone())
            .child(label().text(name.clone()).color(TEXT).font_size(14.))
            .child(label().text(detail).color(MUTED).font_size(12.));
        if encrypted && unlocked {
            let lock_name = name.clone();
            row = row.child(
                Button::new()
                    .flat()
                    .on_press(move |_| lock_named_key(editor, lock_name.clone()))
                    .child(label().text("Lock").color(ACCENT).font_size(12.)),
            );
        } else if encrypted {
            let unlock_name = name.clone();
            row = row.child(
                Button::new()
                    .flat()
                    .on_press(move |_| open_unlock_key(editor, unlock_name.clone()))
                    .child(label().text("Unlock").color(ACCENT).font_size(12.)),
            );
        }
        let edit_id = key_id.clone();
        let delete_id = key_id.clone();
        let edit_label = format!("Edit {name}");
        let delete_label = format!("Delete {name}");
        row = row.child(
            Button::new()
                .flat()
                .on_press(move |_| open_edit_key(editor, edit_id.clone()))
                .child(label().text(edit_label).color(ACCENT).font_size(12.)),
        );
        row = row.child(
            Button::new()
                .flat()
                .on_press(move |_| delete_named_key(editor, delete_id.clone()))
                .child(label().text(delete_label).color(ACCENT).font_size(12.)),
        );
        pane = pane.child(row);
    }
    pane = pane.child(label().text("Groups").color(MUTED).font_size(12.));
    let mut groups: Vec<_> = view.store.groups.values().cloned().collect();
    groups.sort_by(|left, right| left.name.cmp(&right.name));
    for group in groups {
        let edit_id = group.id.clone();
        let delete_id = group.id.clone();
        let edit_label = format!("Edit {}", group.name);
        let delete_label = format!("Delete {}", group.name);
        pane = pane.child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(6., 0., 0., 0.))
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_alt(group.name.clone())
                .child(label().text(group.name).color(TEXT).font_size(14.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_edit_group(editor, edit_id.clone()))
                        .child(label().text(edit_label).color(ACCENT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| delete_named_group(editor, delete_id.clone()))
                        .child(label().text(delete_label).color(ACCENT).font_size(12.)),
                ),
        );
    }
    pane = pane.child(label().text("Tags").color(MUTED).font_size(12.));
    let mut tags: Vec<_> = view.store.tags.values().cloned().collect();
    tags.sort_by(|left, right| left.name.cmp(&right.name));
    for tag in tags {
        let edit_id = tag.id.clone();
        let delete_id = tag.id.clone();
        let edit_label = format!("Edit {}", tag.name);
        let delete_label = format!("Delete {}", tag.name);
        pane = pane.child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(6., 0., 0., 0.))
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_alt(tag.name.clone())
                .child(label().text(tag.name).color(TEXT).font_size(14.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_edit_tag(editor, edit_id.clone()))
                        .child(label().text(edit_label).color(ACCENT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| delete_named_tag(editor, delete_id.clone()))
                        .child(label().text(delete_label).color(ACCENT).font_size(12.)),
                ),
        );
    }
    pane = pane.child(label().text("Host bindings").color(MUTED).font_size(12.));
    let mut bindings: Vec<_> = view.store.host_bindings.keys().cloned().collect();
    bindings.sort();
    for alias in bindings {
        let alias_for_edit = alias.clone();
        let alias_for_delete = alias.clone();
        let edit_label = format!("Edit {alias}");
        pane = pane.child(
            rect()
                .horizontal()
                .width(Size::fill())
                .padding(Gaps::new(6., 0., 0., 0.))
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_alt(alias.clone())
                .child(label().text(alias).color(TEXT).font_size(14.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_edit_binding(editor, alias_for_edit.clone()))
                        .child(label().text(edit_label).color(ACCENT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| delete_named_binding(editor, alias_for_delete.clone()))
                        .child(label().text("Delete binding").color(ACCENT).font_size(12.)),
                ),
        );
    }
    pane
}

fn binding_form(editor: EditorState) -> impl IntoElement {
    let editing = *editor.pane.read() == EditorPane::EditBinding;
    let title = if editing {
        "Edit host binding"
    } else {
        "Add host binding"
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Host alias", editor.binding_alias, !editing))
        .child(form_field("User", editor.binding_user, true))
        .child(form_field("Primary key", editor.binding_key, true))
        .child(form_field("ProxyJump", editor.binding_jump, true))
        .child(form_field("ProxyCommand", editor.binding_command, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_binding_form(editor))
                        .child(label().text("Save host binding").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn path_key_form(editor: EditorState) -> impl IntoElement {
    let editing = *editor.pane.read() == EditorPane::EditKey;
    let title = if editing { "Edit key" } else { "Add path key" };
    let save = if editing { "Save key" } else { "Save path key" };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Key name", editor.key_name, true))
        .child(form_field("Identity file path", editor.key_path, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_path_key_form(editor))
                        .child(label().text(save).color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn user_form(editor: EditorState) -> impl IntoElement {
    let title = if *editor.pane.read() == EditorPane::EditUser {
        "Edit user"
    } else {
        "Add user"
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Display name", editor.user_name, true))
        .child(form_field("SSH user", editor.user_username, true))
        .child(form_field("HostName", editor.user_host_name, true))
        .child(form_field("ProxyJump", editor.user_proxy_jump, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_user_form(editor))
                        .child(label().text("Save user").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn open_identity(mut editor: EditorState) {
    editor.identity.set(load_identity_view());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::Identity);
    editor.show_side_panel.set(false);
}

fn open_add_user(mut editor: EditorState) {
    editor.editing_id.set(String::new());
    editor.user_name.set(String::new());
    editor.user_username.set(String::new());
    editor.user_host_name.set(String::new());
    editor.user_proxy_jump.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddUser);
    editor.show_side_panel.set(false);
}

fn open_edit_user(mut editor: EditorState, id: String) {
    let view = editor.identity.read().clone();
    let Some(user) = view.store.users.get(&id) else {
        editor
            .action_error
            .set(Some("The selected user was not found.".to_string()));
        return;
    };
    editor.editing_id.set(id);
    editor.user_name.set(user.name.clone());
    editor.user_username.set(user.username.clone());
    editor.user_host_name.set(user.host_name.clone());
    editor.user_proxy_jump.set(user.proxy_jump.clone());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::EditUser);
    editor.show_side_panel.set(false);
}

fn group_form(editor: EditorState) -> impl IntoElement {
    let title = if *editor.pane.read() == EditorPane::EditGroup {
        "Edit group"
    } else {
        "Add group"
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Group name", editor.group_name, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_group_form(editor))
                        .child(label().text("Save group").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn tag_form(editor: EditorState) -> impl IntoElement {
    let title = if *editor.pane.read() == EditorPane::EditTag {
        "Edit tag"
    } else {
        "Add tag"
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text(title).color(TEXT).font_size(18.))
        .child(form_field("Tag name", editor.tag_name, true))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_tag_form(editor))
                        .child(label().text("Save tag").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn open_add_group(mut editor: EditorState) {
    editor.editing_id.set(String::new());
    editor.group_name.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddGroup);
    editor.show_side_panel.set(false);
}

fn open_edit_group(mut editor: EditorState, id: String) {
    let view = editor.identity.read().clone();
    let Some(group) = view.store.groups.get(&id) else {
        editor
            .action_error
            .set(Some("The selected group was not found.".to_string()));
        return;
    };
    editor.editing_id.set(id);
    editor.group_name.set(group.name.clone());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::EditGroup);
    editor.show_side_panel.set(false);
}

fn open_add_tag(mut editor: EditorState) {
    editor.editing_id.set(String::new());
    editor.tag_name.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddTag);
    editor.show_side_panel.set(false);
}

fn open_edit_tag(mut editor: EditorState, id: String) {
    let view = editor.identity.read().clone();
    let Some(tag) = view.store.tags.get(&id) else {
        editor
            .action_error
            .set(Some("The selected tag was not found.".to_string()));
        return;
    };
    editor.editing_id.set(id);
    editor.tag_name.set(tag.name.clone());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::EditTag);
    editor.show_side_panel.set(false);
}

fn open_edit_key(mut editor: EditorState, id: String) {
    let view = editor.identity.read().clone();
    let Some(key) = view.store.keys.get(&id) else {
        editor
            .action_error
            .set(Some("The selected key was not found.".to_string()));
        return;
    };
    editor.editing_id.set(id);
    editor.key_name.set(key.name().to_string());
    match key {
        identity::SshKeyObject::Path {
            identity_file_path, ..
        } => editor.key_path.set(identity_file_path.clone()),
        identity::SshKeyObject::Encrypted { .. } => editor.key_path.set(String::new()),
    }
    editor.action_error.set(None);
    editor.pane.set(EditorPane::EditKey);
    editor.show_side_panel.set(false);
}

fn open_edit_binding(mut editor: EditorState, alias: String) {
    let view = editor.identity.read().clone();
    let Some(binding) = view.store.host_bindings.get(&alias) else {
        editor
            .action_error
            .set(Some("The selected host binding was not found.".to_string()));
        return;
    };
    let user_name = binding
        .user_id
        .as_deref()
        .and_then(|id| view.store.users.get(id))
        .map(|user| user.name.clone())
        .unwrap_or_default();
    let key_name = binding
        .key_refs
        .iter()
        .find(|entry| entry.usage == "primary")
        .or_else(|| binding.key_refs.first())
        .and_then(|entry| view.store.keys.get(&entry.key_id))
        .map(|key| key.name().to_string())
        .unwrap_or_default();
    editor.binding_alias.set(alias);
    editor.binding_user.set(user_name);
    editor.binding_key.set(key_name);
    editor.binding_jump.set(binding.proxy_jump.clone());
    editor
        .binding_command
        .set(binding.legacy_proxy_command.clone());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::EditBinding);
    editor.show_side_panel.set(false);
}

fn open_add_binding(mut editor: EditorState) {
    editor.binding_alias.set(String::new());
    editor.binding_user.set(String::new());
    editor.binding_key.set(String::new());
    editor.binding_jump.set(String::new());
    editor.binding_command.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddBinding);
    editor.show_side_panel.set(false);
}

fn encrypted_key_form(editor: EditorState) -> impl IntoElement {
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text("Add encrypted key").color(TEXT).font_size(18.))
        .child(form_field("Key name", editor.key_name, true))
        .child(multiline_field("Private key", editor.key_private))
        .child(form_field("Public key", editor.key_public, true))
        .child(password_field("Passphrase", editor.key_passphrase))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| save_encrypted_key_form(editor))
                        .child(
                            label()
                                .text("Save encrypted key")
                                .color(TEXT)
                                .font_size(14.),
                        ),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn multiline_field(name: &'static str, value: State<String>) -> impl IntoElement {
    rect()
        .width(Size::fill())
        .padding(Gaps::new(8., 0., 0., 0.))
        .child(label().text(name).color(MUTED).font_size(12.))
        .child(
            Input::new(value)
                .placeholder(name)
                .multiline(true)
                .width(Size::fill())
                .height(Size::px(120.)),
        )
}

fn password_field(name: &'static str, value: State<String>) -> impl IntoElement {
    rect()
        .width(Size::fill())
        .padding(Gaps::new(8., 0., 0., 0.))
        .child(label().text(name).color(MUTED).font_size(12.))
        .child(
            Input::new(value)
                .placeholder(name)
                .mode(InputMode::new_password())
                .width(Size::fill()),
        )
}

fn unlock_key_form(editor: EditorState) -> impl IntoElement {
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .child(label().text("Unlock key").color(TEXT).font_size(18.))
        .child(password_field("Passphrase", editor.key_passphrase))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(12., 0., 0., 0.))
                .child(
                    Button::new()
                        .on_press(move |_| unlock_named_key(editor))
                        .child(label().text("Unlock key").color(TEXT).font_size(14.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| open_identity(editor))
                        .child(label().text("Cancel").color(MUTED).font_size(14.)),
                ),
        )
}

fn open_unlock_key(mut editor: EditorState, name: String) {
    editor.unlock_key_name.set(name);
    editor.key_passphrase.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::UnlockKey);
    editor.show_side_panel.set(false);
}

fn unlock_named_key(mut editor: EditorState) {
    match identity::unlock_key(
        &editor.unlock_key_name.read(),
        &editor.key_passphrase.read(),
    ) {
        Ok(()) => {
            editor.identity.set(load_identity_view());
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Identity);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn delete_named_binding(mut editor: EditorState, alias: String) {
    match identity::delete_host_binding(&alias) {
        Ok(()) => {
            editor.identity.set(load_identity_view());
            editor.action_error.set(None);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn lock_named_key(mut editor: EditorState, name: String) {
    match identity::lock_key(&name) {
        Ok(()) => {
            editor.identity.set(load_identity_view());
            editor.action_error.set(None);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn save_binding_form(editor: EditorState) {
    finish_identity_write(
        editor,
        identity::save_host_binding(
            &editor.binding_alias.read(),
            &editor.binding_user.read(),
            &editor.binding_key.read(),
            &editor.binding_jump.read(),
            &editor.binding_command.read(),
        ),
    );
}

fn open_add_encrypted_key(mut editor: EditorState) {
    editor.key_name.set(String::new());
    editor.key_private.set(String::new());
    editor.key_public.set(String::new());
    editor.key_passphrase.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddEncryptedKey);
    editor.show_side_panel.set(false);
}

fn save_encrypted_key_form(mut editor: EditorState) {
    match identity::save_encrypted_key(
        &editor.key_name.read(),
        &editor.key_private.read(),
        &editor.key_public.read(),
        &editor.key_passphrase.read(),
    ) {
        Ok(()) => {
            editor.identity.set(load_identity_view());
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Identity);
        }
        Err(error) => editor.action_error.set(Some(error)),
    }
}

fn open_add_path_key(mut editor: EditorState) {
    editor.editing_id.set(String::new());
    editor.key_name.set(String::new());
    editor.key_path.set(String::new());
    editor.action_error.set(None);
    editor.pane.set(EditorPane::AddPathKey);
    editor.show_side_panel.set(false);
}

fn save_path_key_form(editor: EditorState) {
    let editing_id = editor.editing_id.read().clone();
    let result = if *editor.pane.read() == EditorPane::EditKey {
        identity::update_key(
            &editing_id,
            &editor.key_name.read(),
            &editor.key_path.read(),
        )
    } else {
        identity::save_path_key(&editor.key_name.read(), &editor.key_path.read())
    };
    finish_identity_write(editor, result);
}

fn save_user_form(editor: EditorState) {
    let editing_id = editor.editing_id.read().clone();
    let existing = if editing_id.is_empty() {
        None
    } else {
        Some(editing_id.as_str())
    };
    finish_identity_write(
        editor,
        identity::save_user_fields(
            existing,
            &editor.user_name.read(),
            &editor.user_username.read(),
            &editor.user_host_name.read(),
            &editor.user_proxy_jump.read(),
        ),
    );
}

fn save_group_form(editor: EditorState) {
    let editing_id = editor.editing_id.read().clone();
    let existing = if editing_id.is_empty() {
        None
    } else {
        Some(editing_id.as_str())
    };
    finish_identity_write(
        editor,
        identity::save_group(existing, &editor.group_name.read()),
    );
}

fn save_tag_form(editor: EditorState) {
    let editing_id = editor.editing_id.read().clone();
    let existing = if editing_id.is_empty() {
        None
    } else {
        Some(editing_id.as_str())
    };
    finish_identity_write(
        editor,
        identity::save_tag(existing, &editor.tag_name.read()),
    );
}

fn delete_named_user(editor: EditorState, id: String) {
    finish_identity_write(editor, identity::delete_user(&id));
}

fn delete_named_group(editor: EditorState, id: String) {
    finish_identity_write(editor, identity::delete_group(&id));
}

fn delete_named_tag(editor: EditorState, id: String) {
    finish_identity_write(editor, identity::delete_tag(&id));
}

fn delete_named_key(editor: EditorState, id: String) {
    finish_identity_write(editor, identity::delete_key(&id));
}

fn finish_identity_write(mut editor: EditorState, result: Result<(), String>) {
    match result {
        Ok(()) => {
            editor.identity.set(load_identity_view());
            editor.action_error.set(None);
            editor.pane.set(EditorPane::Identity);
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
