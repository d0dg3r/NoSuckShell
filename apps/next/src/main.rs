mod hosts;
mod quick_connect;
mod session;
mod ssh_edit;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hosts::{HostList, load_host_list};
use session::{
    host_key_changed, host_key_question_waiting, prepare_quick_session, prepare_session,
    QuickConnectTarget,
};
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
    QuickConnect,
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
    quick_mode: State<quick_connect::QuickConnectMode>,
    quick_wizard_step: State<u8>,
    quick_host: State<String>,
    quick_user: State<String>,
    quick_command: State<String>,
    quick_identity: State<String>,
    quick_jump: State<String>,
    quick_proxy: State<String>,
    quick_auto_trust: State<bool>,
}

#[derive(Clone)]
struct OpenSession {
    title: String,
    handle: TerminalHandle,
    transcript: Arc<Mutex<String>>,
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
        quick_mode: use_state(|| quick_connect::QuickConnectMode::Smart),
        quick_wizard_step: use_state(|| 1),
        quick_host: use_state(String::new),
        quick_user: use_state(String::new),
        quick_command: use_state(String::new),
        quick_identity: use_state(String::new),
        quick_jump: use_state(String::new),
        quick_proxy: use_state(String::new),
        quick_auto_trust: use_state(|| false),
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
                workspace_pane(editor, open_session, session_error, terminal_id).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(
                editor,
                open_session,
                session_error,
                terminal_id,
            ))
            .child(workspace_pane(
                editor,
                open_session,
                session_error,
                terminal_id,
            ))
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
            rect().padding(Gaps::new(0., 10., 8., 10.)).child(
                Button::new()
                    .flat()
                    .on_press(move |_| open_raw(editor))
                    .child(label().text("Edit SSH config").color(ACCENT).font_size(12.)),
            ),
        )
        .child(host_rows(
            editor,
            open_session,
            session_error,
            terminal_id,
        ))
        .child(
            rect().padding(Gaps::new(0., 10., 8., 10.)).child(
                Button::new()
                    .flat()
                    .on_press(move |_| open_quick_connect(editor))
                    .child(label().text("Quick connect").color(ACCENT).font_size(12.)),
            ),
        )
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
            session_error.set(None);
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
        title: alias.to_string(),
        handle,
        transcript,
    })
}

fn open_quick_session(target: QuickConnectTarget, terminal_id: TerminalId) -> Result<OpenSession, String> {
    let title = quick_connect_title(&target);
    let backend = prepare_quick_session(target)?;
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
        title,
        handle,
        transcript,
    })
}

fn quick_connect_title(target: &QuickConnectTarget) -> String {
    if target.user.is_empty() {
        format!("Quick: {}", target.host)
    } else {
        format!("Quick: {}@{}", target.user, target.host)
    }
}

fn workspace_pane(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
    match *editor.pane.read() {
        EditorPane::Workspace => split_workspace(open_session).into_element(),
        EditorPane::Add | EditorPane::Edit => host_form(editor).into_element(),
        EditorPane::Raw => raw_editor(editor).into_element(),
        EditorPane::QuickConnect => {
            quick_connect_form(editor, open_session, session_error, terminal_id).into_element()
        }
    }
}

fn split_workspace(open_session: State<Option<OpenSession>>) -> impl IntoElement {
    let session_focus = use_a11y();
    let session = open_session.read().clone();
    let title = session
        .as_ref()
        .map(|session| session.title.clone())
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

fn open_quick_connect(mut editor: EditorState) {
    editor.quick_host.set(String::new());
    editor.quick_user.set(quick_connect::default_user());
    editor.quick_command.set(String::new());
    editor.quick_wizard_step.set(1);
    editor.action_error.set(None);
    editor.pane.set(EditorPane::QuickConnect);
    editor.show_side_panel.set(false);
}

fn quick_connect_form(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
    let mode = *editor.quick_mode.read();
    let wizard_step = *editor.quick_wizard_step.read();
    let auto_trust = *editor.quick_auto_trust.read();
    let mut form = rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(GROUND)
        .padding(Gaps::new_all(16.))
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt("Quick connect")
        .child(label().text("Quick connect").color(TEXT).font_size(18.))
        .child(
            rect()
                .horizontal()
                .padding(Gaps::new(8., 0., 8., 0.))
                .child(mode_button(editor, "Smart form", quick_connect::QuickConnectMode::Smart, mode))
                .child(mode_button(editor, "Wizard", quick_connect::QuickConnectMode::Wizard, mode))
                .child(mode_button(editor, "Command", quick_connect::QuickConnectMode::Command, mode)),
        );
    match mode {
        quick_connect::QuickConnectMode::Smart => {
            form = form
                .child(form_field("Host", editor.quick_host, true))
                .child(form_field("User", editor.quick_user, true));
        }
        quick_connect::QuickConnectMode::Wizard if wizard_step == 1 => {
            form = form
                .child(label().text("Step 1 of 2: Host").color(MUTED).font_size(12.))
                .child(form_field("Host", editor.quick_host, true));
        }
        quick_connect::QuickConnectMode::Wizard => {
            form = form
                .child(label().text("Step 2 of 2: User").color(MUTED).font_size(12.))
                .child(form_field("User", editor.quick_user, true));
        }
        quick_connect::QuickConnectMode::Command => {
            form = form.child(form_field("Target command", editor.quick_command, true));
        }
    }
    if mode != quick_connect::QuickConnectMode::Wizard || wizard_step == 2 {
        form = form
            .child(form_field("Identity file", editor.quick_identity, true))
            .child(form_field("Proxy jump", editor.quick_jump, true))
            .child(form_field("Proxy command", editor.quick_proxy, true));
    }
    form = form.child(
        Button::new()
            .flat()
            .on_press(move |_| {
                let mut auto_trust = editor.quick_auto_trust;
                let next = !*auto_trust.read();
                auto_trust.set(next);
            })
            .child(
                label()
                    .text(if auto_trust {
                        "Auto-trust on"
                    } else {
                        "Auto-trust off"
                    })
                    .color(ACCENT)
                    .font_size(12.),
            ),
    );
    let wizard_host_step = mode == quick_connect::QuickConnectMode::Wizard && wizard_step == 1;
    form.child(
        rect()
            .horizontal()
            .padding(Gaps::new(12., 0., 0., 0.))
            .child(if wizard_host_step {
                Button::new()
                    .on_press(move |_| {
                        start_quick_connect(editor, open_session, session_error, terminal_id)
                    })
                    .child(label().text("Next").color(TEXT).font_size(14.))
                    .into_element()
            } else {
                Button::new()
                    .on_press(move |_| {
                        start_quick_connect(editor, open_session, session_error, terminal_id)
                    })
                    .child(label().text("Start quick connect").color(TEXT).font_size(14.))
                    .into_element()
            })
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| close_editor(editor))
                    .child(label().text("Cancel").color(MUTED).font_size(14.)),
            ),
    )
}

fn mode_button(
    editor: EditorState,
    name: &'static str,
    wanted: quick_connect::QuickConnectMode,
    current: quick_connect::QuickConnectMode,
) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| {
            let mut mode = editor.quick_mode;
            mode.set(wanted);
            let mut step = editor.quick_wizard_step;
            step.set(1);
        })
        .child(
            label()
                .text(name)
                .color(if current == wanted { ACCENT } else { MUTED })
                .font_size(12.),
        )
}

fn start_quick_connect(
    mut editor: EditorState,
    mut open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
) {
    let mode = *editor.quick_mode.read();
    if mode == quick_connect::QuickConnectMode::Wizard && *editor.quick_wizard_step.read() == 1 {
        match quick_connect::parse_request(
            mode,
            &editor.quick_host.read(),
            &editor.quick_user.read(),
            &editor.quick_command.read(),
            &editor.quick_identity.read(),
            &editor.quick_jump.read(),
            &editor.quick_proxy.read(),
            *editor.quick_auto_trust.read(),
        ) {
            Ok(_) => {
                editor.action_error.set(None);
                editor.quick_wizard_step.set(2);
            }
            Err(error) => editor.action_error.set(Some(error)),
        }
        return;
    }
    match quick_connect::parse_request(
        mode,
        &editor.quick_host.read(),
        &editor.quick_user.read(),
        &editor.quick_command.read(),
        &editor.quick_identity.read(),
        &editor.quick_jump.read(),
        &editor.quick_proxy.read(),
        *editor.quick_auto_trust.read(),
    ) {
        Ok(target) => match open_quick_session(target, terminal_id) {
            Ok(session) => {
                editor.action_error.set(None);
                session_error.set(None);
                editor.pane.set(EditorPane::Workspace);
                editor.show_side_panel.set(false);
                open_session.set(Some(session));
            }
            Err(message) => {
                open_session.set(None);
                session_error.set(Some(message));
            }
        },
        Err(error) => editor.action_error.set(Some(error)),
    }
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
