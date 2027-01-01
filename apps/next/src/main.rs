mod hosts;
mod session;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hosts::{load_host_list, HostList};
use session::{host_key_changed, host_key_question_waiting, prepare_session};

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
    let show_side_panel = use_state(|| false);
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
        let side_visible = *show_side_panel.read();
        rect()
            .expanded()
            .child(narrow_switcher(show_side_panel))
            .child(if side_visible {
                side_panel(open_session, session_error, show_side_panel, terminal_id).into_element()
            } else {
                split_workspace(open_session).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(
                open_session,
                session_error,
                show_side_panel,
                terminal_id,
            ))
            .child(split_workspace(open_session))
    };

    let startup = GlobalContexts::get().get_context::<StartupError>();
    let hosts = GlobalContexts::get().get_context::<HostList>();
    let session_message = session_error.read().clone();
    let changed = open_session.read().as_ref().and_then(|session| {
        let text = session.transcript.lock().ok()?.clone();
        host_key_changed(&text).then(|| "The host key has changed.".to_string())
    });
    let error = startup.0.or(hosts.error).or(session_message).or(changed);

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
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    show_side_panel: State<bool>,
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
                .padding(Gaps::new_all(10.))
                .child(label().text("Hosts").color(MUTED).font_size(12.)),
        )
        .child(host_rows(
            open_session,
            session_error,
            show_side_panel,
            terminal_id,
        ))
}

fn host_rows(
    mut open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    mut show_side_panel: State<bool>,
    terminal_id: TerminalId,
) -> impl IntoElement {
    let list = GlobalContexts::get().get_context::<HostList>();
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
                    rect().a11y_alt(connect_label).child(
                        Button::new()
                            .flat()
                            .on_press(move |_| {
                                show_side_panel.set(false);
                                match open_saved_host(&alias, terminal_id) {
                                    Ok(session) => {
                                        session_error.set(None);
                                        open_session.set(Some(session));
                                    }
                                    Err(message) => {
                                        open_session.set(None);
                                        session_error.set(Some(message));
                                    }
                                }
                            })
                            .child(label().text("Connect").color(ACCENT).font_size(12.)),
                    ),
                ),
        );
    }
    rows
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
