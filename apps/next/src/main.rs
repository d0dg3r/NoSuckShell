mod hetzner;

use std::fs;
use std::path::PathBuf;

use freya::prelude::*;
use hetzner::HetznerState;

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

    launch(
        LaunchConfig::new()
            .with_global_context(StartupError(error))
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

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let show_side_panel = use_state(|| false);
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

    let body = if narrow {
        let side_visible = *show_side_panel.read();
        rect()
            .expanded()
            .child(narrow_switcher(show_side_panel))
            .child(if side_visible {
                side_panel(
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
                )
                .into_element()
            } else {
                split_workspace().into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(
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
            ))
            .child(split_workspace())
    };

    let startup = GlobalContexts::get().get_context::<StartupError>();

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
        .child(error_bar(startup.0))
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
                .padding(Gaps::new_all(10.))
                .child(label().text("Hosts").color(MUTED).font_size(12.))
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

fn split_workspace() -> impl IntoElement {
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
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(2.))
                        .background(ACCENT),
                ),
        )
        .child(
            rect().expanded().background(PANE).border(
                Border::new()
                    .fill(LINE)
                    .width(1.)
                    .alignment(BorderAlignment::Inner),
            ),
        )
}
