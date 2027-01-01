use std::fs;
use std::path::PathBuf;

use freya::prelude::*;

mod proxmux_api;
mod proxmux_secret;
mod proxmux_store;

use proxmux_api::{fetch_inventory, test_connection, InventoryItem};
use proxmux_store::{load, new_cluster_id, save, ProxmuxFile, StoredCluster};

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

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let show_side_panel = use_state(|| false);
    let proxmux_open = use_state(|| false);
    let proxmux = use_state(|| load(&next_data_dir()));
    let adding_cluster = use_state(|| false);
    let editing_cluster_id = use_state(|| None::<String>);
    let confirming_remove = use_state(|| false);
    let cluster_name = use_state(String::new);
    let cluster_url = use_state(String::new);
    let cluster_user = use_state(String::new);
    let cluster_password = use_state(String::new);
    let cluster_cert_file = use_state(String::new);
    let proxmux_status = use_state(String::new);
    let inventory = use_state(Vec::<InventoryItem>::new);
    let inventory_search = use_state(String::new);
    let selected_inventory = use_state(|| None::<String>);
    let favorites_only = use_state(|| false);
    let http_proxy = use_state(|| load(&next_data_dir()).http_proxy_url);
    let cluster_totp = use_state(String::new);
    let cluster_failover = use_state(String::new);
    let cluster_insecure = use_state(|| false);

    let body = if narrow {
        let side_visible = *show_side_panel.read();
        rect()
            .expanded()
            .child(narrow_switcher(show_side_panel))
            .child(if side_visible {
                side_panel(
                    proxmux_open,
                    proxmux,
                    adding_cluster,
                    editing_cluster_id,
                    confirming_remove,
                    cluster_name,
                    cluster_url,
                    cluster_user,
                    cluster_password,
                    cluster_cert_file,
                    cluster_totp,
                    cluster_failover,
                    cluster_insecure,
                    proxmux_status,
                    inventory,
                    inventory_search,
                    selected_inventory,
                    favorites_only,
                    http_proxy,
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
                proxmux_open,
                proxmux,
                adding_cluster,
                editing_cluster_id,
                confirming_remove,
                cluster_name,
                cluster_url,
                cluster_user,
                cluster_password,
                cluster_cert_file,
                cluster_totp,
                cluster_failover,
                cluster_insecure,
                proxmux_status,
                inventory,
                inventory_search,
                selected_inventory,
                favorites_only,
                http_proxy,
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
    mut proxmux_open: State<bool>,
    proxmux: State<ProxmuxFile>,
    adding_cluster: State<bool>,
    editing_cluster_id: State<Option<String>>,
    confirming_remove: State<bool>,
    cluster_name: State<String>,
    cluster_url: State<String>,
    cluster_user: State<String>,
    cluster_password: State<String>,
    cluster_cert_file: State<String>,
    cluster_totp: State<String>,
    cluster_failover: State<String>,
    cluster_insecure: State<bool>,
    proxmux_status: State<String>,
    inventory: State<Vec<InventoryItem>>,
    inventory_search: State<String>,
    selected_inventory: State<Option<String>>,
    favorites_only: State<bool>,
    http_proxy: State<String>,
) -> impl IntoElement {
    let showing_proxmux = *proxmux_open.read();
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
                .padding(Gaps::new(8., 10., 8., 10.))
                .spacing(8.)
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| proxmux_open.set(false))
                        .child(
                            label()
                                .text("Hosts")
                                .color(if showing_proxmux { MUTED } else { ACCENT })
                                .font_size(12.),
                        ),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| proxmux_open.set(true))
                        .child(
                            label()
                                .text("PROXMUX")
                                .color(if showing_proxmux { ACCENT } else { MUTED })
                                .font_size(12.),
                        ),
                ),
        )
        .child(if showing_proxmux {
            proxmux_panel(
                proxmux,
                adding_cluster,
                editing_cluster_id,
                confirming_remove,
                cluster_name,
                cluster_url,
                cluster_user,
                cluster_password,
                cluster_cert_file,
                cluster_totp,
                cluster_failover,
                cluster_insecure,
                proxmux_status,
                inventory,
                inventory_search,
                selected_inventory,
                favorites_only,
                http_proxy,
            )
            .into_element()
        } else {
            rect()
                .padding(Gaps::new_all(10.))
                .child(label().text("Hosts").color(MUTED).font_size(12.))
                .into_element()
        })
}

fn format_uptime(seconds: u64) -> String {
    if seconds >= 3600 {
        let hours = seconds / 3600;
        if hours == 1 {
            "1 hour".to_string()
        } else {
            format!("{hours} hours")
        }
    } else if seconds >= 60 {
        let minutes = seconds / 60;
        if minutes == 1 {
            "1 minute".to_string()
        } else {
            format!("{minutes} minutes")
        }
    } else if seconds == 1 {
        "1 second".to_string()
    } else {
        format!("{seconds} seconds")
    }
}

fn clear_cluster_form(
    mut cluster_name: State<String>,
    mut cluster_url: State<String>,
    mut cluster_user: State<String>,
    mut cluster_password: State<String>,
    mut cluster_cert_file: State<String>,
    mut cluster_totp: State<String>,
    mut cluster_failover: State<String>,
    mut cluster_insecure: State<bool>,
) {
    cluster_name.set(String::new());
    cluster_url.set(String::new());
    cluster_user.set(String::new());
    cluster_password.set(String::new());
    cluster_cert_file.set(String::new());
    cluster_totp.set(String::new());
    cluster_failover.set(String::new());
    cluster_insecure.set(false);
}

fn proxmux_panel(
    mut proxmux: State<ProxmuxFile>,
    mut adding_cluster: State<bool>,
    mut editing_cluster_id: State<Option<String>>,
    mut confirming_remove: State<bool>,
    mut cluster_name: State<String>,
    mut cluster_url: State<String>,
    mut cluster_user: State<String>,
    mut cluster_password: State<String>,
    mut cluster_cert_file: State<String>,
    mut cluster_totp: State<String>,
    mut cluster_failover: State<String>,
    mut cluster_insecure: State<bool>,
    mut proxmux_status: State<String>,
    mut inventory: State<Vec<InventoryItem>>,
    inventory_search: State<String>,
    mut selected_inventory: State<Option<String>>,
    mut favorites_only: State<bool>,
    http_proxy: State<String>,
) -> impl IntoElement {
    let state = proxmux.read().clone();
    let adding = *adding_cluster.read();
    let editing = editing_cluster_id.read().clone();
    let confirming = *confirming_remove.read();
    let form_open = adding || editing.is_some();
    let status = proxmux_status.read().clone();
    let items = inventory.read().clone();
    let search = inventory_search.read().clone();
    let selected = selected_inventory.read().clone();
    let only_favorites = *favorites_only.read();
    let mut panel = rect()
        .width(Size::fill())
        .padding(Gaps::new_all(10.))
        .spacing(8.)
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt("PROXMUX")
        .child(label().text("Clusters").color(TEXT).font_size(14.))
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    editing_cluster_id.set(None);
                    confirming_remove.set(false);
                    clear_cluster_form(
                        cluster_name,
                        cluster_url,
                        cluster_user,
                        cluster_password,
                        cluster_cert_file,
                        cluster_totp,
                        cluster_failover,
                        cluster_insecure,
                    );
                    adding_cluster.set(true);
                })
                .child(label().text("Add cluster").color(TEXT).font_size(13.)),
        );

    if state.clusters.is_empty() {
        panel = panel.child(
            label()
                .text("No clusters yet.")
                .color(MUTED)
                .font_size(12.),
        );
    } else {
        for cluster in &state.clusters {
            let active = state.active_cluster_id.as_deref() == Some(cluster.id.as_str());
            let title = if active {
                format!("{} (active)", cluster.name)
            } else {
                cluster.name.clone()
            };
            let cluster_id = cluster.id.clone();
            panel = panel.child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let mut next = proxmux.read().clone();
                        if next.active_cluster_id.as_deref() == Some(cluster_id.as_str()) {
                            return;
                        }
                        next.active_cluster_id = Some(cluster_id.clone());
                        if save(&next_data_dir(), &next).is_ok() {
                            proxmux.set(next);
                            inventory.set(Vec::new());
                            selected_inventory.set(None);
                            favorites_only.set(false);
                            proxmux_status.set(String::new());
                            confirming_remove.set(false);
                        }
                    })
                    .child(
                        label()
                            .text(title)
                            .color(if active { ACCENT } else { TEXT })
                            .font_size(16.),
                    ),
            );
        }
        panel = panel
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let current = proxmux.read().clone();
                        let Some(id) = current.active_cluster_id.clone() else {
                            proxmux_status
                                .set("Add a cluster before testing the connection.".to_string());
                            return;
                        };
                        let Some(cluster) = current.clusters.iter().find(|cluster| cluster.id == id)
                        else {
                            proxmux_status
                                .set("Add a cluster before testing the connection.".to_string());
                            return;
                        };
                        match test_connection(cluster, &current.http_proxy_url) {
                        Ok(()) => {
                            proxmux_status.set("The cluster connection succeeded.".to_string());
                            match fetch_inventory(cluster, &current.http_proxy_url) {
                                    Ok(rows) => inventory.set(rows),
                                    Err(err) => {
                                        inventory.set(Vec::new());
                                        proxmux_status.set(err.message);
                                    }
                                }
                            }
                            Err(err) => {
                                inventory.set(Vec::new());
                                proxmux_status.set(err.message);
                            }
                        }
                    })
                    .child(label().text("Test connection").color(TEXT).font_size(13.)),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let current = proxmux.read().clone();
                        let Some(id) = current.active_cluster_id.clone() else {
                            return;
                        };
                        let Some(cluster) = current.clusters.iter().find(|cluster| cluster.id == id)
                        else {
                            return;
                        };
                        adding_cluster.set(false);
                        confirming_remove.set(false);
                        cluster_name.set(cluster.name.clone());
                        cluster_url.set(cluster.url.clone());
                        cluster_user.set(cluster.user.clone());
                        cluster_password.set(String::new());
                        cluster_cert_file.set(String::new());
                        cluster_totp.set(cluster.totp.clone());
                        cluster_failover.set(cluster.failover_urls.join("\n"));
                        cluster_insecure.set(cluster.allow_insecure_tls);
                        editing_cluster_id.set(Some(id));
                    })
                    .child(label().text("Edit cluster").color(TEXT).font_size(13.)),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| confirming_remove.set(true))
                    .child(label().text("Remove cluster").color(TEXT).font_size(13.)),
            );
    }

    if confirming {
        panel = panel
            .child(
                label()
                    .text("Remove this cluster?")
                    .color(TEXT)
                    .font_size(12.),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let mut next = proxmux.read().clone();
                        let Some(id) = next.active_cluster_id.clone() else {
                            confirming_remove.set(false);
                            return;
                        };
                        next.clusters.retain(|cluster| cluster.id != id);
                        next.active_cluster_id = next.clusters.first().map(|cluster| cluster.id.clone());
                        if save(&next_data_dir(), &next).is_ok() {
                            proxmux.set(next);
                            inventory.set(Vec::new());
                            proxmux_status.set(String::new());
                            confirming_remove.set(false);
                            editing_cluster_id.set(None);
                            adding_cluster.set(false);
                        }
                    })
                    .child(label().text("Confirm").color(TEXT).font_size(13.)),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| confirming_remove.set(false))
                    .child(label().text("Cancel").color(TEXT).font_size(13.)),
            );
    }

    if !status.is_empty() {
        panel = panel.child(label().text(status).color(TEXT).font_size(12.));
    }

    if !form_open && !state.clusters.is_empty() {
        panel = panel.child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let current = proxmux.read().clone();
                    let Some(id) = current.active_cluster_id.clone() else {
                        return;
                    };
                    let Some(cluster) = current.clusters.iter().find(|cluster| cluster.id == id)
                    else {
                        return;
                    };
                    match fetch_inventory(cluster, &current.http_proxy_url) {
                        Ok(rows) => {
                            inventory.set(rows);
                            proxmux_status.set(String::new());
                        }
                        Err(err) => {
                            inventory.set(Vec::new());
                            proxmux_status.set(err.message);
                        }
                    }
                })
                .child(label().text("Refresh").color(TEXT).font_size(13.)),
        );
    }

    if !form_open {
        panel = panel
            .child(label().text("HTTP proxy").color(MUTED).font_size(12.))
            .child(
                Input::new(http_proxy)
                    .placeholder("HTTP proxy")
                    .width(Size::fill()),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let mut next = proxmux.read().clone();
                        next.http_proxy_url = http_proxy.read().trim().to_string();
                        if save(&next_data_dir(), &next).is_ok() {
                            proxmux.set(next);
                            proxmux_status.set("The HTTP proxy was saved.".to_string());
                        }
                    })
                    .child(label().text("Save proxy").color(TEXT).font_size(13.)),
            );
    }

    if !form_open && !items.is_empty() {
        panel = panel
            .child(label().text("Search").color(MUTED).font_size(12.))
            .child(
                Input::new(inventory_search)
                    .placeholder("Search inventory")
                    .width(Size::fill()),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| favorites_only.set(!only_favorites))
                    .child(
                        label()
                            .text(if only_favorites {
                                "Show all"
                            } else {
                                "Favorites"
                            })
                            .color(TEXT)
                            .font_size(13.),
                    ),
            );
        let query = search.trim().to_lowercase();
        let active_favorites = state
            .clusters
            .iter()
            .find(|cluster| state.active_cluster_id.as_deref() == Some(cluster.id.as_str()))
            .map(|cluster| cluster.favorites.clone())
            .unwrap_or_default();
        for item in &items {
            if !query.is_empty()
                && !item.name.to_lowercase().contains(&query)
                && !item.kind.to_lowercase().contains(&query)
            {
                continue;
            }
            if only_favorites && !active_favorites.iter().any(|key| key == &item.key) {
                continue;
            }
            let item_key = item.key.clone();
            let chosen = selected.as_deref() == Some(item.key.as_str());
            let guest = !item.template && (item.kind == "VM" || item.kind == "LXC");
            let metrics = if guest {
                format!(
                    "uptime {}  cpu {}  memory {}",
                    format_uptime(item.uptime),
                    (item.cpu * 100.0).round() as u64,
                    item.mem / (1024 * 1024)
                )
            } else {
                String::new()
            };
            panel = panel.child(
                Button::new()
                    .flat()
                    .on_press(move |_| selected_inventory.set(Some(item_key.clone())))
                    .child(
                        rect()
                            .child(
                                label()
                                    .text(format!("{} {}", item.kind, item.name))
                                    .color(if chosen { ACCENT } else { TEXT })
                                    .font_size(14.),
                            )
                            .child(if metrics.is_empty() {
                                rect().into_element()
                            } else {
                                label()
                                    .text(metrics)
                                    .color(MUTED)
                                    .font_size(14.)
                                    .into_element()
                            }),
                    ),
            );
        }
        if let Some(key) = selected.clone() {
            let already = active_favorites.iter().any(|favorite| favorite == &key);
            panel = panel.child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let mut next = proxmux.read().clone();
                        let Some(id) = next.active_cluster_id.clone() else {
                            return;
                        };
                        let Some(cluster) = next.clusters.iter_mut().find(|cluster| cluster.id == id)
                        else {
                            return;
                        };
                        if let Some(index) = cluster.favorites.iter().position(|favorite| favorite == &key)
                        {
                            cluster.favorites.remove(index);
                        } else {
                            cluster.favorites.push(key.clone());
                        }
                        if save(&next_data_dir(), &next).is_ok() {
                            proxmux.set(next);
                        }
                    })
                    .child(
                        label()
                            .text(if already {
                                "Remove favorite"
                            } else {
                                "Add favorite"
                            })
                            .color(TEXT)
                            .font_size(13.),
                    ),
            );
        }
    }

    if form_open {
        panel = panel
            .child(label().text("Name").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_name)
                    .placeholder("Cluster name")
                    .width(Size::fill()),
            )
            .child(label().text("URL").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_url)
                    .placeholder("Cluster URL")
                    .width(Size::fill()),
            )
            .child(label().text("User").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_user)
                    .placeholder("Cluster user")
                    .width(Size::fill()),
            )
            .child(label().text("Password").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_password)
                    .placeholder("Cluster password")
                    .mode(InputMode::new_password())
                    .width(Size::fill()),
            )
            .child(label().text("TOTP").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_totp)
                    .placeholder("TOTP")
                    .width(Size::fill()),
            )
            .child(label().text("Failover URL").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_failover)
                    .placeholder("Failover URL")
                    .width(Size::fill()),
            )
            .child(label().text("Certificate file").color(MUTED).font_size(12.))
            .child(
                Input::new(cluster_cert_file)
                    .placeholder("Certificate file")
                    .width(Size::fill()),
            )
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| {
                        let next = !*cluster_insecure.read();
                        cluster_insecure.set(next);
                    })
                    .child(
                        label()
                            .text(if *cluster_insecure.read() {
                                "Allow insecure TLS: on"
                            } else {
                                "Allow insecure TLS"
                            })
                            .color(TEXT)
                            .font_size(15.),
                    ),
            )
            .child(
                Button::new()
                    .on_press(move |_| {
                        let name = cluster_name.read().trim().to_string();
                        let url = cluster_url.read().trim().to_string();
                        let user = cluster_user.read().trim().to_string();
                        let password = cluster_password.read().to_string();
                        let cert_file = cluster_cert_file.read().trim().to_string();
                        let totp = cluster_totp.read().trim().to_string();
                        let allow_insecure_tls = *cluster_insecure.read();
                        let failover_urls: Vec<String> = cluster_failover
                            .read()
                            .lines()
                            .map(|line| line.trim().to_string())
                            .filter(|line| !line.is_empty())
                            .collect();
                        let editing_id = editing_cluster_id.read().clone();
                        if name.is_empty() || url.is_empty() || user.is_empty() {
                            return;
                        }
                        if editing_id.is_none() && password.is_empty() {
                            return;
                        }
                        let mut next = proxmux.read().clone();
                        if let Some(id) = editing_id {
                            let Some(cluster) =
                                next.clusters.iter_mut().find(|cluster| cluster.id == id)
                            else {
                                return;
                            };
                            cluster.name = name;
                            cluster.url = url;
                            cluster.user = user;
                            cluster.totp = totp.clone();
                            cluster.failover_urls = failover_urls.clone();
                            cluster.allow_insecure_tls = allow_insecure_tls;
                            if !password.is_empty() {
                                cluster.password = password;
                            }
                            if !cert_file.is_empty() {
                                match fs::read_to_string(&cert_file) {
                                    Ok(pem) => cluster.trusted_cert_pem = pem,
                                    Err(_) => {
                                        proxmux_status.set(
                                            "The cluster certificate file could not be read."
                                                .to_string(),
                                        );
                                        return;
                                    }
                                }
                            }
                        } else {
                            let trusted_cert_pem = if cert_file.is_empty() {
                                String::new()
                            } else {
                                match fs::read_to_string(&cert_file) {
                                    Ok(pem) => pem,
                                    Err(_) => {
                                        proxmux_status.set(
                                            "The cluster certificate file could not be read."
                                                .to_string(),
                                        );
                                        return;
                                    }
                                }
                            };
                            let id = new_cluster_id(&name);
                            next.clusters.push(StoredCluster {
                                id: id.clone(),
                                name,
                                url,
                                user,
                                password,
                            password_encrypted: None,
                            totp,
                            failover_urls,
                                allow_insecure_tls,
                            trusted_cert_pem,
                            favorites: Vec::new(),
                        });
                            if next.active_cluster_id.is_none() {
                                next.active_cluster_id = Some(id);
                            }
                        }
                        if save(&next_data_dir(), &next).is_ok() {
                            proxmux.set(next);
                            adding_cluster.set(false);
                            editing_cluster_id.set(None);
                            clear_cluster_form(
                                cluster_name,
                                cluster_url,
                                cluster_user,
                                cluster_password,
                                cluster_cert_file,
                                cluster_totp,
                                cluster_failover,
                                cluster_insecure,
                            );
                        }
                    })
                    .child(label().text("Save").color(TEXT).font_size(13.)),
            );
    }

    panel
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
