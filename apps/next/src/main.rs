mod hetzner;
mod hosts;
mod session;
mod ssh_edit;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::clipboard::Clipboard;
use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hetzner::HetznerState;
use hosts::{HostList, load_host_list};
use session::{
    host_key_changed, host_key_question_waiting, prepare_local_session, prepare_session,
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio runtime");
    let _runtime = runtime.enter();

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideView {
    Hosts,
    HetznerCloud,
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

#[derive(Clone)]
struct OpenSession {
    id: u64,
    alias: String,
    handle: TerminalHandle,
    transcript: Arc<Mutex<String>>,
}

#[derive(Clone, Copy)]
struct BroadcastState {
    on: State<bool>,
    targets: State<Vec<u64>>,
    failure: State<Option<String>>,
    next_session_id: State<u64>,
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
    let side_view = use_state(|| SideView::Hosts);
    let hetzner_state = use_state(|| hetzner::load_state(&next_data_dir()));
    let adding_project = use_state(|| false);
    let project_name = use_state(String::new);
    let project_token = use_state(String::new);
    let editing_project = use_state(|| None::<String>);
    let removing_project = use_state(|| None::<String>);
    let hetzner_servers = use_state(Vec::<hetzner::HetznerServer>::new);
    let hetzner_error = use_state(|| None::<String>);
    let server_search = use_state(String::new);
    let favorites_only = use_state(|| false);
    let pending_power = use_state(|| None::<(String, String)>);
    let open_session = use_state(|| None::<OpenSession>);
    let session_error = use_state(|| None::<String>);
    let broadcast = BroadcastState {
        on: use_state(|| false),
        targets: use_state(Vec::<u64>::new),
        failure: use_state(|| None::<String>),
        next_session_id: use_state(|| 1_u64),
    };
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
                side_panel(
                    editor,
                    side_view,
                    hetzner_state,
                    adding_project,
                    project_name,
                    project_token,
                    editing_project,
                    removing_project,
                    hetzner_servers,
                    hetzner_error,
                    server_search,
                    favorites_only,
                    pending_power,
                    open_session,
                    session_error,
                    terminal_id,
                    broadcast,
                )
                .into_element()
            } else {
                workspace_pane(editor, open_session, broadcast).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(
                editor,
                side_view,
                hetzner_state,
                adding_project,
                project_name,
                project_token,
                editing_project,
                removing_project,
                hetzner_servers,
                hetzner_error,
                server_search,
                favorites_only,
                pending_power,
                open_session,
                session_error,
                terminal_id,
                broadcast,
            ))
            .child(workspace_pane(editor, open_session, broadcast))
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
        .or(changed)
        .or(broadcast.failure.read().clone());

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
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .background(GROUND)
                .child(
                    rect()
                        .width(if narrow {
                            Size::fill()
                        } else {
                            Size::px(340.)
                        })
                        .child(broadcast_bar(broadcast, open_session)),
                ),
        )
        .child(error_bar(error))
}

fn broadcast_bar(
    mut broadcast: BroadcastState,
    open_session: State<Option<OpenSession>>,
) -> impl IntoElement {
    let on = *broadcast.on.read();
    let target_count = broadcast.targets.read().len();
    let status = if on { "Broadcast on" } else { "Broadcast off" };
    let targets = format!("Targets {target_count}");
    let toggle = if on {
        "Turn off broadcast"
    } else {
        "Turn on broadcast"
    };
    let session = open_session.read().clone();
    let session_id = session.as_ref().map(|session| session.id);
    let is_target =
        session_id.is_some_and(|id| broadcast.targets.read().iter().any(|target| *target == id));
    let target_action = if is_target {
        "Clear broadcast target"
    } else {
        "Set as broadcast target"
    };
    rect()
        .width(Size::fill())
        .padding(Gaps::new(8., 10., 8., 10.))
        .background(SIDE)
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt(format!("{status}, {targets}"))
        .child(label().text(status).color(TEXT).font_size(14.))
        .child(
            label()
                .text(targets.clone())
                .color(TEXT)
                .font_size(14.)
                .a11y_alt(targets),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let next = !*broadcast.on.read();
                    broadcast.on.set(next);
                    if !next {
                        broadcast.targets.set(Vec::new());
                        broadcast.failure.set(None);
                    }
                })
                .child(label().text(toggle).color(TEXT).font_size(14.)),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let Some(id) = session_id else {
                        return;
                    };
                    if !*broadcast.on.read() {
                        return;
                    }
                    let mut targets = broadcast.targets.read().clone();
                    if let Some(index) = targets.iter().position(|target| *target == id) {
                        targets.remove(index);
                    } else {
                        targets.push(id);
                    }
                    broadcast.targets.set(targets);
                })
                .child(label().text(target_action).color(TEXT).font_size(14.)),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    if !*broadcast.on.read() {
                        return;
                    }
                    let Some(id) = session_id else {
                        return;
                    };
                    let mut targets = broadcast.targets.read().clone();
                    if !targets.iter().any(|target| *target == id) {
                        targets.push(id);
                    }
                    broadcast.targets.set(targets);
                })
                .child(label().text("All visible").color(TEXT).font_size(14.)),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    broadcast.targets.set(Vec::new());
                })
                .child(label().text("Clear targets").color(TEXT).font_size(14.)),
        )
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
    mut side_view: State<SideView>,
    hetzner_state: State<HetznerState>,
    adding_project: State<bool>,
    project_name: State<String>,
    project_token: State<String>,
    editing_project: State<Option<String>>,
    removing_project: State<Option<String>>,
    hetzner_servers: State<Vec<hetzner::HetznerServer>>,
    hetzner_error: State<Option<String>>,
    server_search: State<String>,
    favorites_only: State<bool>,
    pending_power: State<Option<(String, String)>>,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
    broadcast: BroadcastState,
) -> impl IntoElement {
    let view = *side_view.read();
    rect()
        .width(Size::px(340.))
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
                .padding(Gaps::new(4., 8., 4., 8.))
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| side_view.set(SideView::Hosts))
                        .child(
                            label()
                                .text("Hosts")
                                .color(if view == SideView::Hosts {
                                    ACCENT
                                } else {
                                    MUTED
                                })
                                .font_size(13.),
                        ),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| {
                            side_view.set(SideView::HetznerCloud);
                            reload_hetzner_servers(hetzner_servers, hetzner_error);
                        })
                        .child(
                            label()
                                .text("Hetzner Cloud")
                                .color(if view == SideView::HetznerCloud {
                                    ACCENT
                                } else {
                                    MUTED
                                })
                                .font_size(13.),
                        ),
                ),
        )
        .child(match view {
            SideView::Hosts => rect()
                .width(Size::fill())
                .height(Size::flex(1.))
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
                            .on_press(move |_| {
                                start_local_session(
                                    editor,
                                    open_session,
                                    session_error,
                                    terminal_id,
                                    broadcast,
                                );
                            })
                            .child(label().text("Local session").color(ACCENT).font_size(12.)),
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
                    broadcast,
                ))
                .into_element(),
            SideView::HetznerCloud => hetzner_panel(
                hetzner_state,
                adding_project,
                project_name,
                project_token,
                editing_project,
                removing_project,
                hetzner_servers,
                hetzner_error,
                server_search,
                favorites_only,
                pending_power,
            )
            .into_element(),
        })
}

fn hetzner_panel(
    mut hetzner_state: State<HetznerState>,
    mut adding_project: State<bool>,
    mut project_name: State<String>,
    mut project_token: State<String>,
    mut editing_project: State<Option<String>>,
    mut removing_project: State<Option<String>>,
    hetzner_servers: State<Vec<hetzner::HetznerServer>>,
    hetzner_error: State<Option<String>>,
    server_search: State<String>,
    mut favorites_only: State<bool>,
    mut pending_power: State<Option<(String, String)>>,
) -> impl IntoElement {
    let state = hetzner_state.read().clone();
    let adding = *adding_project.read();
    let editing_id = editing_project.read().clone();
    let removing_id = removing_project.read().clone();
    let mut panel = rect()
        .width(Size::fill())
        .padding(Gaps::new_all(10.))
        .child(label().text("Hetzner Cloud").color(TEXT).font_size(14.));

    for project in &state.projects {
        let project_id = project.id.clone();
        let active_id = project.id.clone();
        let remove_id = project.id.clone();
        let project_name_value = project.name.clone();
        let is_active = state.active_project_id.as_deref() == Some(project.id.as_str());
        let mut project_block = rect().width(Size::fill()).child(
            label()
                .text(project.name.clone())
                .color(TEXT)
                .font_size(16.),
        );
        if is_active {
            project_block = project_block.child(
                label()
                    .text(format!("Selected: {}", project.name))
                    .color(TEXT)
                    .font_size(14.),
            );
        } else {
            project_block = project_block.child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        if let Ok(saved) = hetzner::set_active_project(&next_data_dir(), &active_id)
                        {
                            hetzner_state.set(saved);
                            reload_hetzner_servers(hetzner_servers, hetzner_error);
                        }
                    })
                    .child(label().text("Use this project").color(TEXT).font_size(14.)),
            );
        }
        panel = panel.child(
            project_block.child(
                rect()
                    .horizontal()
                    .width(Size::fill())
                    .child(
                        Button::new()
                            .flat()
                            .on_press(move |_| {
                                project_name.set(project_name_value.clone());
                                project_token.set(String::new());
                                editing_project.set(Some(project_id.clone()));
                                adding_project.set(false);
                                removing_project.set(None);
                            })
                            .child(label().text("Edit project").color(TEXT).font_size(14.)),
                    )
                    .child(
                        Button::new()
                            .flat()
                            .on_press(move |_| {
                                removing_project.set(Some(remove_id.clone()));
                                editing_project.set(None);
                                adding_project.set(false);
                            })
                            .child(label().text("Remove project").color(TEXT).font_size(14.)),
                    ),
            ),
        );
    }

    if let Some(id) = removing_id {
        panel = panel
            .child(
                label()
                    .text("Remove this project?")
                    .color(TEXT)
                    .font_size(14.),
            )
            .child(
                Button::new()
                    .on_press(move |_| removing_project.set(None))
                    .child(label().text("Keep project").color(TEXT).font_size(14.)),
            )
            .child(
                Button::new()
                    .on_press(move |_| {
                        if let Ok(saved) = hetzner::remove_project(&next_data_dir(), &id) {
                            hetzner_state.set(saved);
                            reload_hetzner_servers(hetzner_servers, hetzner_error);
                        }
                        removing_project.set(None);
                    })
                    .child(label().text("Confirm remove").color(TEXT).font_size(14.)),
            );
    }

    panel = panel.child(
        Button::new()
            .on_press(move |_| adding_project.set(true))
            .child(label().text("Add project").color(TEXT).font_size(13.)),
    );

    if adding || editing_id.is_some() {
        panel = panel
            .child(label().text("Project name").color(MUTED).font_size(12.))
            .child(
                Input::new(project_name)
                    .placeholder("Project name")
                    .width(Size::fill()),
            )
            .child(label().text("API token").color(MUTED).font_size(12.))
            .child(
                Input::new(project_token)
                    .placeholder("API token")
                    .mode(InputMode::new_password())
                    .width(Size::fill()),
            )
            .child(
                Button::new()
                    .on_press(move |_| {
                        let name = project_name.read().clone();
                        let token = project_token.read().clone();
                        let result = if let Some(id) = editing_project.read().clone() {
                            hetzner::edit_project(&next_data_dir(), &id, &name, &token)
                        } else {
                            hetzner::add_project(&next_data_dir(), &name, &token)
                        };
                        if let Ok(saved) = result {
                            hetzner_state.set(saved);
                            project_name.set(String::new());
                            project_token.set(String::new());
                            adding_project.set(false);
                            editing_project.set(None);
                            reload_hetzner_servers(hetzner_servers, hetzner_error);
                        }
                    })
                    .child(label().text("Save").color(TEXT).font_size(13.)),
            );
    }

    if let Some(message) = hetzner_error.read().clone() {
        panel = panel.child(label().text(message).color(TEXT).font_size(13.));
    }

    panel = panel
        .child(label().text("Search servers").color(TEXT).font_size(14.))
        .child(
            Input::new(server_search)
                .placeholder("Search servers")
                .width(Size::fill()),
        )
        .child(
            Button::new()
                .on_press(move |_| reload_hetzner_servers(hetzner_servers, hetzner_error))
                .child(label().text("Refresh servers").color(TEXT).font_size(14.)),
        )
        .child(
            Button::new()
                .on_press(move |_| {
                    let next = !*favorites_only.read();
                    favorites_only.set(next);
                })
                .child(
                    label()
                        .text(if *favorites_only.read() {
                            "Show all servers"
                        } else {
                            "Favorites only"
                        })
                        .color(TEXT)
                        .font_size(14.),
                ),
        );

    let query = server_search.read().trim().to_lowercase();
    let only_favorites = *favorites_only.read();
    for server in hetzner_servers.read().iter() {
        if !query.is_empty() && !server.name.to_lowercase().contains(&query) {
            continue;
        }
        if only_favorites && !hetzner::is_favorite(&state, &server.id) {
            continue;
        }
        let server_id = server.id.clone();
        let favorite = hetzner::is_favorite(&state, &server.id);
        let running = server.status == "running";
        let mut server_block = rect()
            .width(Size::fill())
            .child(
                label()
                    .text(format!("{} {}", server.name, server.status))
                    .color(TEXT)
                    .font_size(15.),
            )
            .child(
                label()
                    .text(format!("{} {}", server.ipv4, server.ipv6))
                    .color(TEXT)
                    .font_size(13.),
            )
            .child(
                label()
                    .text(format!(
                        "{} {} {} {}",
                        server.server_type, server.cpu, server.memory, server.disk
                    ))
                    .color(TEXT)
                    .font_size(13.),
            )
            .child(
                label()
                    .text(format!("{} {}", server.datacenter, server.image))
                    .color(TEXT)
                    .font_size(13.),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        if let Ok(saved) = hetzner::toggle_favorite(&next_data_dir(), &server_id) {
                            hetzner_state.set(saved);
                        }
                    })
                    .child(
                        label()
                            .text(if favorite {
                                "Remove favorite"
                            } else {
                                "Mark favorite"
                            })
                            .color(TEXT)
                            .font_size(14.),
                    ),
            );
        if running {
            server_block = server_block
                .child(power_button(
                    "Shutdown server",
                    server.id.clone(),
                    "shutdown",
                    false,
                    pending_power,
                    hetzner_servers,
                    hetzner_error,
                ))
                .child(power_button(
                    "Stop server",
                    server.id.clone(),
                    "poweroff",
                    true,
                    pending_power,
                    hetzner_servers,
                    hetzner_error,
                ))
                .child(power_button(
                    "Reboot server",
                    server.id.clone(),
                    "reboot",
                    false,
                    pending_power,
                    hetzner_servers,
                    hetzner_error,
                ))
                .child(power_button(
                    "Reset server",
                    server.id.clone(),
                    "reset",
                    true,
                    pending_power,
                    hetzner_servers,
                    hetzner_error,
                ));
        } else {
            server_block = server_block.child(power_button(
                "Start server",
                server.id.clone(),
                "poweron",
                false,
                pending_power,
                hetzner_servers,
                hetzner_error,
            ));
        }
        panel = panel.child(server_block);
    }

    if let Some((server_id, action)) = pending_power.read().clone() {
        let question = if action == "reset" {
            "Reset this server?"
        } else {
            "Stop this server?"
        };
        let confirm = if action == "reset" {
            "Confirm reset"
        } else {
            "Confirm stop"
        };
        panel = panel
            .child(label().text(question).color(TEXT).font_size(14.))
            .child(
                Button::new()
                    .on_press(move |_| pending_power.set(None))
                    .child(
                        label()
                            .text("Keep server running")
                            .color(TEXT)
                            .font_size(14.),
                    ),
            )
            .child(
                Button::new()
                    .on_press(move |_| {
                        run_server_action(
                            server_id.clone(),
                            action.clone(),
                            hetzner_servers,
                            hetzner_error,
                        );
                        pending_power.set(None);
                    })
                    .child(label().text(confirm).color(TEXT).font_size(14.)),
            );
    }

    ScrollView::new()
        .width(Size::fill())
        .height(Size::flex(1.))
        .child(panel)
}

fn power_button(
    title: &'static str,
    server_id: String,
    action: &'static str,
    ask_first: bool,
    mut pending_power: State<Option<(String, String)>>,
    servers: State<Vec<hetzner::HetznerServer>>,
    error: State<Option<String>>,
) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| {
            if ask_first {
                pending_power.set(Some((server_id.clone(), action.to_string())));
                return;
            }
            run_server_action(server_id.clone(), action.to_string(), servers, error);
        })
        .child(label().text(title).color(TEXT).font_size(14.))
}

fn reload_hetzner_servers(
    mut servers: State<Vec<hetzner::HetznerServer>>,
    mut error: State<Option<String>>,
) {
    spawn_in_window(async move {
        let result = tokio::task::spawn_blocking(|| hetzner::list_servers(&next_data_dir())).await;
        match result {
            Ok(Ok(loaded)) => {
                servers.set(loaded);
                error.set(None);
            }
            Ok(Err(message)) => {
                servers.set(Vec::new());
                error.set(Some(message));
            }
            Err(_) => {
                servers.set(Vec::new());
                error.set(Some("Hetzner servers could not be loaded.".to_string()));
            }
        }
    });
}

fn run_server_action(
    server_id: String,
    action: String,
    servers: State<Vec<hetzner::HetznerServer>>,
    mut error: State<Option<String>>,
) {
    spawn_in_window(async move {
        let result = tokio::task::spawn_blocking(move || {
            hetzner::server_action(&next_data_dir(), &server_id, &action)
        })
        .await;
        match result {
            Ok(Ok(())) => reload_hetzner_servers(servers, error),
            Ok(Err(message)) => error.set(Some(message)),
            Err(_) => error.set(Some("The Hetzner server action failed.".to_string())),
        }
    });
}

fn host_rows(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
    broadcast: BroadcastState,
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
                                            broadcast,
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
    open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
    broadcast: BroadcastState,
    alias: &str,
) {
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    match open_saved_host(alias, terminal_id, broadcast) {
        Ok(session) => {
            session_error.set(None);
            replace_session(open_session, broadcast, Some(session));
        }
        Err(message) => {
            replace_session(open_session, broadcast, None);
            session_error.set(Some(message));
        }
    }
}

fn start_local_session(
    mut editor: EditorState,
    open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
    broadcast: BroadcastState,
) {
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    match open_local_session(terminal_id, broadcast) {
        Ok(session) => {
            session_error.set(None);
            replace_session(open_session, broadcast, Some(session));
        }
        Err(message) => {
            replace_session(open_session, broadcast, None);
            session_error.set(Some(message));
        }
    }
}

fn replace_session(
    mut open_session: State<Option<OpenSession>>,
    mut broadcast: BroadcastState,
    session: Option<OpenSession>,
) {
    let previous = open_session.read().as_ref().map(|session| session.id);
    if let Some(id) = previous {
        let mut targets = broadcast.targets.read().clone();
        targets.retain(|target| *target != id);
        broadcast.targets.set(targets);
    }
    open_session.set(session);
}

fn next_session_id(mut broadcast: BroadcastState) -> u64 {
    let id = *broadcast.next_session_id.read();
    broadcast.next_session_id.set(id.wrapping_add(1).max(1));
    id
}

fn open_local_session(
    terminal_id: TerminalId,
    broadcast: BroadcastState,
) -> Result<OpenSession, String> {
    let backend = prepare_local_session()?;
    let transcript = backend.transcript();
    let handle = TerminalHandle::new(terminal_id, backend, None)
        .map_err(|_| "The local shell could not be started.".to_string())?;
    Ok(OpenSession {
        id: next_session_id(broadcast),
        alias: "Local session".to_string(),
        handle,
        transcript,
    })
}

fn open_saved_host(
    alias: &str,
    terminal_id: TerminalId,
    broadcast: BroadcastState,
) -> Result<OpenSession, String> {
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
        id: next_session_id(broadcast),
        alias: alias.to_string(),
        handle,
        transcript,
    })
}

fn workspace_pane(
    editor: EditorState,
    open_session: State<Option<OpenSession>>,
    broadcast: BroadcastState,
) -> impl IntoElement {
    match *editor.pane.read() {
        EditorPane::Workspace => split_workspace(open_session, broadcast).into_element(),
        EditorPane::Add | EditorPane::Edit => host_form(editor).into_element(),
        EditorPane::Raw => raw_editor(editor).into_element(),
    }
}

fn split_workspace(
    open_session: State<Option<OpenSession>>,
    broadcast: BroadcastState,
) -> impl IntoElement {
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
        let origin = session.clone();
        let origin_for_paste = session.clone();
        session_focus.request_focus();
        pane = pane.child(
            rect().expanded().child(
                Terminal::new(session.handle.clone())
                    .font_family("DejaVu Sans Mono")
                    .a11y_id(session_focus)
                    .a11y_alt("Session view")
                    .on_mouse_down(move |_| session_focus.request_focus())
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_paste_shortcut(&event.key, event.modifiers) {
                            send_session_paste(&origin_for_paste, open_session, broadcast);
                            return;
                        }
                        send_session_key(
                            &origin,
                            open_session,
                            broadcast,
                            &event.key,
                            event.modifiers,
                        );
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
                        // Trust host confirms only the session that asked.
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

fn is_paste_shortcut(key: &Key, modifiers: Modifiers) -> bool {
    let paste_key = matches!(key, Key::Character(ch) if ch.eq_ignore_ascii_case("v"));
    let insert = matches!(key, Key::Named(NamedKey::Insert));
    (paste_key
        && modifiers.contains(Modifiers::SHIFT)
        && (modifiers.contains(Modifiers::CONTROL) || modifiers.contains(Modifiers::META)))
        || (insert && modifiers.contains(Modifiers::SHIFT))
}

fn read_clipboard_text() -> Option<String> {
    if let Ok(text) = Clipboard::get()
        && !text.is_empty()
    {
        return Some(text);
    }
    #[cfg(target_os = "linux")]
    {
        let output = Command::new("wl-paste").arg("-n").output().ok()?;
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn sanitize_session_paste(input: &str) -> String {
    if input.contains('\u{FFFD}') {
        return String::new();
    }
    let mut out = String::new();
    for ch in input.chars() {
        if ch == '\0' {
            continue;
        }
        if ch == '\n' || ch == '\r' || ch == '\t' {
            out.push(ch);
            continue;
        }
        let cp = ch as u32;
        if cp < 0x20 || cp == 0x7f || (0x80..=0x9f).contains(&cp) {
            continue;
        }
        out.push(ch);
    }
    out
}

fn broadcast_destinations(
    origin: &OpenSession,
    open_session: State<Option<OpenSession>>,
    broadcast: BroadcastState,
) -> Vec<OpenSession> {
    let on = *broadcast.on.read();
    let targets = broadcast.targets.read().clone();
    if !on || targets.is_empty() {
        return vec![origin.clone()];
    }
    let current = open_session.read().clone();
    let mut destinations = Vec::new();
    for id in targets {
        if origin.id == id {
            destinations.push(origin.clone());
        } else if let Some(session) = current.as_ref()
            && session.id == id
        {
            destinations.push(session.clone());
        }
    }
    destinations
}

fn send_session_key(
    origin: &OpenSession,
    open_session: State<Option<OpenSession>>,
    broadcast: BroadcastState,
    key: &Key,
    modifiers: Modifiers,
) {
    let destinations = broadcast_destinations(origin, open_session, broadcast);
    let origin_receives = destinations.iter().any(|session| session.id == origin.id);
    if origin_receives && destinations.len() == 1 {
        let _ = origin.handle.write_key(key, modifiers);
        return;
    }

    apply_origin_view_key(origin, key);
    if matches!(key, Key::Named(NamedKey::Shift)) {
        let _ = origin.handle.write_key(key, modifiers);
        return;
    }
    let Some(bytes) = session_key_bytes(origin, key, modifiers) else {
        return;
    };
    write_broadcast_bytes(&destinations, &bytes, broadcast);
}

fn send_session_paste(
    origin: &OpenSession,
    open_session: State<Option<OpenSession>>,
    broadcast: BroadcastState,
) {
    let Some(text) = read_clipboard_text() else {
        return;
    };
    let clean = sanitize_session_paste(&text);
    if clean.is_empty() {
        return;
    }
    let destinations = broadcast_destinations(origin, open_session, broadcast);
    let mut failures = Vec::new();
    for session in &destinations {
        if session.handle.paste(&clean).is_err() {
            failures.push(session.alias.clone());
        }
    }
    show_broadcast_failures(failures, broadcast);
}

fn write_broadcast_bytes(destinations: &[OpenSession], bytes: &[u8], broadcast: BroadcastState) {
    let mut failures = Vec::new();
    for session in destinations {
        if session.handle.write(bytes).is_err() {
            failures.push(session.alias.clone());
        }
    }
    show_broadcast_failures(failures, broadcast);
}

fn show_broadcast_failures(failures: Vec<String>, mut broadcast: BroadcastState) {
    if failures.is_empty() {
        broadcast.failure.set(None);
        return;
    }
    let names = failures.join(", ");
    broadcast
        .failure
        .set(Some(format!("Broadcast could not send input to {names}.")));
}

fn apply_origin_view_key(origin: &OpenSession, key: &Key) {
    match key {
        Key::Named(NamedKey::Home) => origin.handle.scroll(i32::MAX),
        Key::Named(NamedKey::End) => {
            if origin.handle.term().display_offset() != 0 {
                origin.handle.scroll_to_bottom();
            }
        }
        _ => {}
    }
}

fn session_key_bytes(origin: &OpenSession, key: &Key, modifiers: Modifiers) -> Option<Vec<u8>> {
    let shift = modifiers.contains(Modifiers::SHIFT);
    let ctrl = modifiers.contains(Modifiers::CONTROL);
    let alt = modifiers.contains(Modifiers::ALT);
    let modifier = || 1 + shift as u8 + (alt as u8) * 2 + (ctrl as u8) * 4;
    Some(match key {
        Key::Character(ch) if ctrl && ch.len() == 1 => vec![ch.as_bytes()[0] & 0x1f],
        Key::Named(NamedKey::Enter) if shift || ctrl => {
            format!("\x1b[13;{}u", modifier()).into_bytes()
        }
        Key::Named(NamedKey::Enter) => b"\r".to_vec(),
        Key::Named(NamedKey::Backspace) if ctrl => vec![0x08],
        Key::Named(NamedKey::Backspace) if alt => vec![0x1b, 0x7f],
        Key::Named(NamedKey::Backspace) => vec![0x7f],
        Key::Named(NamedKey::Delete) if alt || ctrl || shift => {
            format!("\x1b[3;{}~", modifier()).into_bytes()
        }
        Key::Named(NamedKey::Delete) => b"\x1b[3~".to_vec(),
        Key::Named(NamedKey::Tab) if shift => b"\x1b[Z".to_vec(),
        Key::Named(NamedKey::Tab) => b"\t".to_vec(),
        Key::Named(NamedKey::Escape) => vec![0x1b],
        Key::Named(
            dir @ (NamedKey::ArrowUp
            | NamedKey::ArrowDown
            | NamedKey::ArrowLeft
            | NamedKey::ArrowRight),
        ) => {
            let ch = match dir {
                NamedKey::ArrowUp => 'A',
                NamedKey::ArrowDown => 'B',
                NamedKey::ArrowRight => 'C',
                NamedKey::ArrowLeft => 'D',
                _ => unreachable!(),
            };
            if shift || ctrl {
                format!("\x1b[1;{}{ch}", modifier()).into_bytes()
            } else {
                vec![0x1b, b'[', ch as u8]
            }
        }
        Key::Named(NamedKey::Home) => {
            if origin.handle.term().display_offset() != 0 {
                return None;
            }
            if shift || ctrl {
                format!("\x1b[1;{}H", modifier()).into_bytes()
            } else {
                b"\x1b[H".to_vec()
            }
        }
        Key::Named(NamedKey::End) => {
            if origin.handle.term().display_offset() != 0 {
                return None;
            }
            if shift || ctrl {
                format!("\x1b[1;{}F", modifier()).into_bytes()
            } else {
                b"\x1b[F".to_vec()
            }
        }
        Key::Character(ch) => ch.as_bytes().to_vec(),
        _ => return None,
    })
}
