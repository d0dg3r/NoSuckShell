mod hetzner;
mod hosts;
mod identity;
mod metadata;
mod quick_connect;
mod session;
mod ssh_edit;
mod views;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hetzner::HetznerState;
use hosts::{load_host_list, HostList, ListedHost};
use identity::{load_identity_view, IdentityView};
use metadata::{
    last_use_label, load_metadata, parse_tag_draft, save_metadata, sync_jump_host_tag, HostKeyPolicy,
    HostMetadata, HostMetadataStore,
};
use session::{
    host_key_changed, host_key_question_waiting, prepare_local_session, prepare_quick_session,
    prepare_session, QuickConnectTarget,
};
use ssh_edit::HostFields;
use views::{
    compare_rows, default_all_order, display_user, evaluate_group, host_matches_search, load_views,
    save_views, FilterRule, HostRow, SortRule, ViewProfile,
};

mod proxmux_actions;
mod proxmux_api;
mod proxmux_console;
mod proxmux_secret;
mod proxmux_spice;
mod proxmux_store;

use proxmux_actions::{
    guest_details, node_ssh_target, offered_power_actions, run_power_action, GuestDetails, PowerAction,
    SshTarget,
};
use proxmux_api::{safe_node_name, fetch_inventory, test_connection, InventoryItem};
use proxmux_console::ConsoleBackend;
use proxmux_spice::{guest_is_spice_capable, open_spice_console, remove_leftover_spice_files};
use proxmux_store::{load as load_proxmux, new_cluster_id, save as save_proxmux, ProxmuxFile, StoredCluster};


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

#[derive(Clone)]
struct StartupData {
    data_dir: PathBuf,
    metadata: HostMetadataStore,
    views: Vec<ViewProfile>,
    metadata_writable: bool,
    views_writable: bool,
}

#[derive(Clone, PartialEq)]
struct ViewDraft {
    id: Option<String>,
    name: String,
    field: String,
    operator: String,
    value: String,
    sort_field: String,
    sort_direction: String,
}

impl Default for ViewDraft {
    fn default() -> Self {
        Self {
            id: None,
            name: String::new(),
            field: "host".to_string(),
            operator: "contains".to_string(),
            value: String::new(),
            sort_field: "host".to_string(),
            sort_direction: "asc".to_string(),
        }
    }
}

#[derive(Clone, Copy)]
struct WindowState {
    metadata: State<HostMetadataStore>,
    saved_views: State<Vec<ViewProfile>>,
    save_error: State<Option<String>>,
    selected_view: State<String>,
    search: State<String>,
    port: State<String>,
    tag: State<String>,
    status: State<String>,
    recent_only: State<bool>,
    selected_alias: State<Option<String>>,
    tag_draft: State<String>,
    default_user_draft: State<String>,
    view_draft: State<ViewDraft>,
    view_name: State<String>,
    view_value: State<String>,
    view_editor_open: State<bool>,
    editor: EditorState,
}

#[derive(Clone, Copy, PartialEq)]
enum EditorPane {
    Workspace,
    Add,
    Edit,
    Raw,
    QuickConnect,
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
    quick_mode: State<quick_connect::QuickConnectMode>,
    quick_wizard_step: State<u8>,
    quick_host: State<String>,
    quick_user: State<String>,
    quick_command: State<String>,
    quick_identity: State<String>,
    quick_jump: State<String>,
    quick_proxy: State<String>,
    quick_auto_trust: State<bool>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideView {
    Hosts,
    Proxmux,
    HetznerCloud,
}

#[derive(Clone, Copy)]
struct ProxmuxUi {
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
    spice_ready: State<Option<String>>,
    guest_details: State<Option<GuestDetails>>,
    pending_guest_power: State<Option<PendingGuestPower>>,
}

#[derive(Clone, PartialEq)]
struct PendingGuestPower {
    cluster_id: String,
    item: InventoryItem,
    action: PowerAction,
}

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
    if error.is_none() {
        remove_leftover_spice_files(&dir);
    }
    identity::clear_runtime_keys();
    let host_list = load_host_list();
    let identity_view = load_identity_view();
    let (metadata, metadata_error, metadata_writable) = if error.is_some() {
        (HostMetadataStore::default(), None, false)
    } else {
        match load_metadata(&dir) {
            Ok(store) => (store, None, true),
            Err(message) => (HostMetadataStore::default(), Some(message), false),
        }
    };
    let (saved_views, views_error, views_writable) = if error.is_some() {
        (Vec::new(), None, false)
    } else {
        match load_views(&dir) {
            Ok(views) => (views, None, true),
            Err(message) => (Vec::new(), Some(message), false),
        }
    };

    launch(
        LaunchConfig::new()
            .with_global_context(StartupError(
                error
                    .or(host_list.error.clone())
                    .or(metadata_error)
                    .or(views_error),
            ))
            .with_global_context(host_list)
            .with_global_context(identity_view)
            .with_global_context(StartupData {
                data_dir: dir,
                metadata,
                views: saved_views,
                metadata_writable,
                views_writable,
            })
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

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let startup_data = GlobalContexts::get().get_context::<StartupData>();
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
        quick_mode: use_state(|| quick_connect::QuickConnectMode::Smart),
        quick_wizard_step: use_state(|| 1),
        quick_host: use_state(String::new),
        quick_user: use_state(String::new),
        quick_command: use_state(String::new),
        quick_identity: use_state(String::new),
        quick_jump: use_state(String::new),
        quick_proxy: use_state(String::new),
        quick_auto_trust: use_state(|| false),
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
    let proxmux_ui = ProxmuxUi {
        proxmux: use_state(|| load_proxmux(&next_data_dir())),
        adding_cluster: use_state(|| false),
        editing_cluster_id: use_state(|| None::<String>),
        confirming_remove: use_state(|| false),
        cluster_name: use_state(String::new),
        cluster_url: use_state(String::new),
        cluster_user: use_state(String::new),
        cluster_password: use_state(String::new),
        cluster_cert_file: use_state(String::new),
        cluster_totp: use_state(String::new),
        cluster_failover: use_state(String::new),
        cluster_insecure: use_state(|| false),
        proxmux_status: use_state(String::new),
        inventory: use_state(Vec::<InventoryItem>::new),
        inventory_search: use_state(String::new),
        selected_inventory: use_state(|| None::<String>),
        favorites_only: use_state(|| false),
        http_proxy: use_state(|| load_proxmux(&next_data_dir()).http_proxy_url),
        spice_ready: use_state(|| None::<String>),
        guest_details: use_state(|| None::<GuestDetails>),
        pending_guest_power: use_state(|| None::<PendingGuestPower>),
    };
    let pending_power = use_state(|| None::<(String, String)>);
    let state = WindowState {
        metadata: use_state(|| startup_data.metadata.clone()),
        saved_views: use_state(|| startup_data.views.clone()),
        save_error: use_state(|| None::<String>),
        selected_view: use_state(|| "All".to_string()),
        search: use_state(String::new),
        port: use_state(String::new),
        tag: use_state(String::new),
        status: use_state(|| "all".to_string()),
        recent_only: use_state(|| false),
        selected_alias: use_state(|| None::<String>),
        tag_draft: use_state(String::new),
        default_user_draft: use_state(|| startup_data.metadata.default_user.clone()),
        view_draft: use_state(ViewDraft::default),
        view_name: use_state(String::new),
        view_value: use_state(String::new),
        view_editor_open: use_state(|| false),
        editor,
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
                side_panel(
                    state,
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
                    proxmux_ui,
                    pending_power,
                    open_session,
                    session_error,
                    terminal_id,
                )
                .into_element()
            } else {
                workspace_pane(editor, open_session, session_error, terminal_id).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(
                state,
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
                proxmux_ui,
                pending_power,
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
        .or(state.save_error.read().clone())
        .or(editor.action_error.read().clone())
        .or(editor.identity.read().error.clone())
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
    state: WindowState,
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
    proxmux_ui: ProxmuxUi,
    pending_power: State<Option<(String, String)>>,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
    let current_view = state.selected_view.read().clone();
    let views = state.saved_views.read().clone();
    let mut view_row = rect()
        .horizontal()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 6., 10.))
        .child(view_button("All", current_view == "All", state.selected_view))
        .child(view_button(
            "Favorites",
            current_view == "Favorites",
            state.selected_view,
        ));
    for view in &views {
        view_row = view_row.child(custom_view_button(
            view.name.clone(),
            current_view == view.name,
            state.selected_view,
        ));
    }
    let panel_view = *side_view.read();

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
                                .color(if panel_view == SideView::Hosts {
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
                        .on_press(move |_| side_view.set(SideView::Proxmux))
                        .child(
                            label()
                                .text("PROXMUX")
                                .color(if panel_view == SideView::Proxmux {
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
                                .color(if panel_view == SideView::HetznerCloud {
                                    ACCENT
                                } else {
                                    MUTED
                                })
                                .font_size(13.),
                        ),
                ),
        )
        .child(match panel_view {
            SideView::Hosts => ScrollView::new()
                .height(Size::flex(1.))
                .child(
                    rect()
                        .width(Size::fill())
                        .child(
                            rect()
                                .horizontal()
                                .width(Size::fill())
                                .padding(Gaps::new(8., 10., 4., 10.))
                                .main_align(Alignment::SpaceBetween)
                                .cross_align(Alignment::Center)
                                .child(label().text("Hosts").color(MUTED).font_size(12.))
                                .child(
                                    rect()
                                        .horizontal()
                                        .cross_align(Alignment::Center)
                                        .child(
                                            Button::new()
                                                .flat()
                                                .on_press(move |_| open_quick_connect(state.editor))
                                                .child(
                                                    label()
                                                        .text("Quick connect")
                                                        .color(ACCENT)
                                                        .font_size(12.),
                                                ),
                                        )
                                        .child(
                                            Button::new()
                                                .flat()
                                                .on_press(move |_| open_add(state.editor))
                                                .child(
                                                    label().text("Add host").color(ACCENT).font_size(12.),
                                                ),
                                        ),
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
                                        .on_press(move |_| {
                                            start_local_session(
                                                state.editor,
                                                open_session,
                                                session_error,
                                                terminal_id,
                                            );
                                        })
                                        .child(
                                            label()
                                                .text("Local session")
                                                .color(ACCENT)
                                                .font_size(12.),
                                        ),
                                )
                                .child(
                                    Button::new()
                                        .flat()
                                        .on_press(move |_| open_raw(state.editor))
                                        .child(
                                            label()
                                                .text("Edit SSH config")
                                                .color(ACCENT)
                                                .font_size(12.),
                                        ),
                                )
                                .child(
                                    Button::new()
                                        .flat()
                                        .on_press(move |_| open_identity(state.editor))
                                        .child(
                                            label()
                                                .text("Identity Store")
                                                .color(ACCENT)
                                                .font_size(12.),
                                        ),
                                ),
                        )
                        .child(view_row)
                        .child(search_and_filters(state))
                        .child(host_rows(state, open_session, session_error, terminal_id))
                        .child(host_organization(state))
                        .child(view_manager(state)),
                )
                .into_element(),
            SideView::Proxmux => ScrollView::new()
                .height(Size::flex(1.))
                .child(proxmux_panel(
                proxmux_ui.proxmux,
                proxmux_ui.adding_cluster,
                proxmux_ui.editing_cluster_id,
                proxmux_ui.confirming_remove,
                proxmux_ui.cluster_name,
                proxmux_ui.cluster_url,
                proxmux_ui.cluster_user,
                proxmux_ui.cluster_password,
                proxmux_ui.cluster_cert_file,
                proxmux_ui.cluster_totp,
                proxmux_ui.cluster_failover,
                proxmux_ui.cluster_insecure,
                proxmux_ui.proxmux_status,
                proxmux_ui.inventory,
                proxmux_ui.inventory_search,
                proxmux_ui.selected_inventory,
                proxmux_ui.favorites_only,
                proxmux_ui.http_proxy,
                proxmux_ui.spice_ready,
                proxmux_ui,
                SessionStart {
                    state,
                    open_session,
                    session_error,
                    terminal_id,
                },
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

fn view_button(
    name: &'static str,
    selected: bool,
    mut selected_view: State<String>,
) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| selected_view.set(name.to_string()))
        .child(
            label()
                .text(name)
                .color(if selected { ACCENT } else { MUTED })
                .font_size(12.),
        )
}

fn custom_view_button(
    name: String,
    selected: bool,
    mut selected_view: State<String>,
) -> impl IntoElement {
    let chosen = name.clone();
    Button::new()
        .flat()
        .on_press(move |_| selected_view.set(chosen.clone()))
        .child(
            label()
                .text(name)
                .color(if selected { ACCENT } else { MUTED })
                .font_size(12.),
        )
}

fn search_and_filters(mut state: WindowState) -> impl IntoElement {
    let recent_only = *state.recent_only.read();
    rect()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 6., 10.))
        .child(
            Input::new(state.search)
                .placeholder("Search hosts")
                .width(Size::fill()),
        )
        .child(
            rect()
                .horizontal()
                .child(
                    Input::new(state.port)
                        .placeholder("Port filter")
                        .width(Size::flex(1.)),
                )
                .child(
                    Input::new(state.tag)
                        .placeholder("Tag filter")
                        .width(Size::flex(1.)),
                ),
        )
        .child(
            rect()
                .horizontal()
                .child(filter_status_button("All statuses", "all", state.status))
                .child(filter_status_button("Connected", "connected", state.status))
                .child(filter_status_button(
                    "Disconnected",
                    "disconnected",
                    state.status,
                )),
        )
        .child(
            rect()
                .horizontal()
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| state.recent_only.set(!recent_only))
                        .child(
                            label()
                                .text(if recent_only {
                                    "Last use only"
                                } else {
                                    "Any last use"
                                })
                                .color(TEXT)
                                .font_size(12.),
                        ),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press(move |_| {
                            state.search.set(String::new());
                            state.port.set(String::new());
                            state.tag.set(String::new());
                            state.status.set("all".to_string());
                            state.recent_only.set(false);
                        })
                        .child(label().text("Reset").color(TEXT).font_size(12.)),
                ),
        )
}

fn filter_status_button(
    label_text: &'static str,
    value: &'static str,
    mut status: State<String>,
) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| status.set(value.to_string()))
        .child(label().text(label_text).color(TEXT).font_size(12.))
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
    mut spice_ready: State<Option<String>>,
    ui: ProxmuxUi,
    start: SessionStart,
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
    let spice_guest = spice_ready.read().clone();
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
                        if save_proxmux(&next_data_dir(), &next).is_ok() {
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
                        if save_proxmux(&next_data_dir(), &next).is_ok() {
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
                        if save_proxmux(&next_data_dir(), &next).is_ok() {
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
            let probe_item = item.clone();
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
                    .on_press(move |_| {
                        selected_inventory.set(Some(item_key.clone()));
                        load_guest_details(ui, probe_item.clone());
                        let current = proxmux.read().clone();
                        let Some(id) = current.active_cluster_id.clone() else {
                            spice_ready.set(None);
                            return;
                        };
                        let Some(cluster) = current.clusters.iter().find(|cluster| cluster.id == id)
                        else {
                            spice_ready.set(None);
                            return;
                        };
                        if guest_is_spice_capable(cluster, &current.http_proxy_url, &probe_item) {
                            spice_ready.set(Some(item_key.clone()));
                        } else {
                            spice_ready.set(None);
                        }
                    })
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
            let chosen_item = items.iter().find(|item| item.key == key).cloned();
            if spice_guest.as_deref() == Some(key.as_str()) {
                let spice_item = items.iter().find(|item| item.key == key).cloned();
                panel = panel.child(
                    Button::new()
                        .flat()
                        .on_press(move |_| {
                            let Some(item) = spice_item.clone() else {
                                return;
                            };
                            let current = proxmux.read().clone();
                            let Some(id) = current.active_cluster_id.clone() else {
                                return;
                            };
                            let Some(cluster) =
                                current.clusters.iter().find(|cluster| cluster.id == id)
                            else {
                                return;
                            };
                            match open_spice_console(
                                &next_data_dir(),
                                cluster,
                                &current.http_proxy_url,
                                &item,
                            ) {
                                Ok(()) => proxmux_status.set(String::new()),
                                Err(message) => proxmux_status.set(message),
                            }
                        })
                        .child(label().text("SPICE").color(TEXT).font_size(13.)),
                );
            }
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
                        if save_proxmux(&next_data_dir(), &next).is_ok() {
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
            if let Some(item) = chosen_item {
                panel = panel.child(inventory_actions(ui, start, &item));
            }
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
                        if save_proxmux(&next_data_dir(), &next).is_ok() {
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

#[derive(Clone, Copy)]
struct SessionStart {
    state: WindowState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
}

fn active_cluster(ui: ProxmuxUi) -> Option<(StoredCluster, String)> {
    let stored = ui.proxmux.read().clone();
    let id = stored.active_cluster_id.clone()?;
    let cluster = stored.clusters.iter().find(|cluster| cluster.id == id)?;
    Some((cluster.clone(), stored.http_proxy_url.clone()))
}

fn load_guest_details(ui: ProxmuxUi, item: InventoryItem) {
    let mut details = ui.guest_details;
    let mut pending = ui.pending_guest_power;
    details.set(None);
    pending.set(None);
    let Some((cluster, proxy)) = active_cluster(ui) else {
        return;
    };
    let key = item.key.clone();
    spawn_in_window(async move {
        let asked = cluster.id.clone();
        let found =
            tokio::task::spawn_blocking(move || guest_details(&cluster, &proxy, &item)).await;
        // Another guest or cluster may have been chosen while this one was asked.
        let current = ui.selected_inventory.read().as_deref() == Some(key.as_str())
            && ui.proxmux.read().active_cluster_id.as_deref() == Some(asked.as_str());
        if let (Ok(found), true) = (found, current) {
            details.set(Some(found));
        }
    });
}

fn request_guest_power(ui: ProxmuxUi, request: PendingGuestPower) {
    let mut status = ui.proxmux_status;
    let mut inventory = ui.inventory;
    let stored = ui.proxmux.read().clone();
    let proxy = stored.http_proxy_url.clone();
    let Some(cluster) = stored
        .clusters
        .into_iter()
        .find(|cluster| cluster.id == request.cluster_id)
    else {
        return;
    };
    spawn_in_window(async move {
        let action = request.action;
        let (asked, asked_proxy, item) = (cluster.clone(), proxy.clone(), request.item.clone());
        let result = tokio::task::spawn_blocking(move || {
            run_power_action(&asked, &asked_proxy, &item, action)
        })
        .await;
        match result {
            Ok(Ok(())) => status.set(action.requested().to_string()),
            Ok(Err(err)) => return status.set(err.message),
            Err(_) => return status.set("The guest power action failed.".to_string()),
        }
        // The cluster works on the request for a moment before the inventory shows it.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let asked = cluster.id.clone();
        let rows = tokio::task::spawn_blocking(move || fetch_inventory(&cluster, &proxy)).await;
        if ui.proxmux.read().active_cluster_id.as_deref() != Some(asked.as_str()) {
            return;
        }
        if let Ok(Ok(rows)) = rows {
            let changed = rows.iter().find(|row| row.key == request.item.key).cloned();
            inventory.set(rows);
            let selected = ui.selected_inventory.read().as_deref() == Some(request.item.key.as_str());
            if let (Some(item), true) = (changed, selected) {
                load_guest_details(ui, item);
            }
        }
    });
}

fn panel_button(title: &'static str, mut press: impl FnMut() + 'static) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| press())
        .child(label().text(title).color(TEXT).font_size(14.))
}

fn inventory_actions(ui: ProxmuxUi, start: SessionStart, item: &InventoryItem) -> impl IntoElement {
    let mut pending = ui.pending_guest_power;
    let details = ui
        .guest_details
        .read()
        .clone()
        .filter(|details| details.key == item.key)
        .unwrap_or_default();
    let mut actions = rect().width(Size::fill());

    for action in offered_power_actions(item, details.paused) {
        let item = item.clone();
        actions = actions.child(panel_button(action.label(), move || {
            let Some((cluster, _)) = active_cluster(ui) else {
                return;
            };
            let request = PendingGuestPower {
                cluster_id: cluster.id,
                item: item.clone(),
                action,
            };
            if action.question().is_some() {
                pending.set(Some(request));
            } else {
                pending.set(None);
                request_guest_power(ui, request);
            }
        }));
    }
    let asked = pending.read().clone().filter(|request| request.item.key == item.key);
    if let Some(request) = asked
        && let Some((question, confirm)) = request.action.question()
    {
        actions = actions
            .child(label().text(question).color(TEXT).font_size(14.))
            .child(panel_button("Keep guest running", move || pending.set(None)))
            .child(panel_button(confirm, move || {
                pending.set(None);
                request_guest_power(ui, request.clone());
            }));
    }

    let node = item.kind == "Node";
    if node || (item.kind == "LXC" && item.status == "running") {
        let item = item.clone();
        let title = if node { "Node shell" } else { "LXC console" };
        actions = actions.child(panel_button(title, move || {
            if let Some((cluster, proxy)) = active_cluster(ui) {
                open_text_console(start, cluster, proxy, item.clone());
            }
        }));
    }
    if node && safe_node_name(&item.node) {
        let node = item.node.clone();
        actions = actions.child(panel_button("SSH to node", move || {
            open_ssh_target(start, &node_ssh_target(&node));
        }));
    }
    if let Some(target) = details.ssh {
        actions = actions.child(panel_button("SSH to guest", move || {
            open_ssh_target(start, &target);
        }));
    }
    actions
}

fn open_ssh_target(start: SessionStart, target: &SshTarget) {
    match target {
        SshTarget::Saved(alias) => connect_saved_host(
            start.state,
            start.open_session,
            start.session_error,
            start.terminal_id,
            alias,
        ),
        SshTarget::Address(address) => {
            show_session(start, open_address(address, start.terminal_id));
        }
    }
}

fn show_session(mut start: SessionStart, session: Result<OpenSession, String>) {
    let mut editor = start.state.editor;
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    match session {
        Ok(session) => {
            start.session_error.set(None);
            start.open_session.set(Some(session));
        }
        Err(message) => {
            start.open_session.set(None);
            start.session_error.set(Some(message));
        }
    }
}

fn open_text_console(start: SessionStart, cluster: StoredCluster, proxy: String, item: InventoryItem) {
    let kind = if item.kind == "Node" { "shell" } else { "console" };
    let alias = format!("{} {kind}", item.name);
    let session = TerminalHandle::new(start.terminal_id, ConsoleBackend::new(cluster, proxy, item), None)
        .map(|handle| OpenSession {
            alias,
            handle,
            transcript: Default::default(),
        })
        .map_err(|_| "The console could not be opened.".to_string());
    show_session(start, session);
}

// An address without a saved host follows the quick connect rules.
fn open_address(address: &str, terminal_id: TerminalId) -> Result<OpenSession, String> {
    open_quick_session(
        QuickConnectTarget {
            host: address.to_string(),
            user: quick_connect::default_user(),
            port: None,
            identity_file: String::new(),
            proxy_jump: String::new(),
            proxy_command: String::new(),
            auto_trust: false,
        },
        terminal_id,
    )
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
    mut state: WindowState,
    open_session: State<Option<OpenSession>>,
    session_error: State<Option<String>>,
    terminal_id: TerminalId,
) -> impl IntoElement {
    let store = state.metadata.read().clone();
    let current_view = state.selected_view.read().clone();
    let search = state.search.read().clone();
    let port = state.port.read().clone();
    let tag = state.tag.read().clone();
    let status = state.status.read().clone();
    let recent_only = *state.recent_only.read();
    let views = state.saved_views.read().clone();
    let custom = views.iter().find(|view| view.name == current_view).cloned();

    let connected_alias = open_session
        .read()
        .as_ref()
        .map(|session| session.alias.clone());
    let list = state.editor.hosts.read().clone();
    let mut rows_model: Vec<(ListedHost, HostMetadata, String)> = list
        .hosts
        .iter()
        .map(|host| {
            let meta = store.host(&host.alias);
            let user = display_user(host, &store);
            (host.clone(), meta, user)
        })
        .collect();

    rows_model.retain(|(host, meta, user)| {
        let connected = connected_alias.as_deref() == Some(host.alias.as_str());
        let row = HostRow {
            host,
            metadata: meta.clone(),
            display_user: user.clone(),
            connected,
        };
        if current_view == "Favorites" && !meta.favorite {
            return false;
        }
        if let Some(view) = &custom {
            if !evaluate_group(&row, &view.filter_group) {
                return false;
            }
        }
        if !host_matches_search(&row, &search) {
            return false;
        }
        if status == "connected" && !connected {
            return false;
        }
        if status == "disconnected" && connected {
            return false;
        }
        if !tag.trim().is_empty()
            && !meta
                .tags
                .iter()
                .any(|item| item.eq_ignore_ascii_case(tag.trim()))
        {
            return false;
        }
        if !port.trim().is_empty() && host.port.to_string() != port.trim() {
            return false;
        }
        if recent_only && meta.last_used_at.is_none() {
            return false;
        }
        true
    });

    rows_model.sort_by(|left, right| {
        let left_row = HostRow {
            host: &left.0,
            metadata: left.1.clone(),
            display_user: left.2.clone(),
            connected: connected_alias.as_deref() == Some(left.0.alias.as_str()),
        };
        let right_row = HostRow {
            host: &right.0,
            metadata: right.1.clone(),
            display_user: right.2.clone(),
            connected: connected_alias.as_deref() == Some(right.0.alias.as_str()),
        };
        if recent_only {
            return right
                .1
                .last_used_at
                .unwrap_or(0)
                .cmp(&left.1.last_used_at.unwrap_or(0));
        }
        if let Some(view) = &custom {
            if view.sort_rules.is_empty() {
                return left
                    .0
                    .alias
                    .to_lowercase()
                    .cmp(&right.0.alias.to_lowercase());
            }
            return compare_rows(&left_row, &right_row, &view.sort_rules);
        }
        default_all_order(&left_row, &right_row)
    });

    let mut rows = rect()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 8., 10.))
        .a11y_role(AccessibilityRole::List)
        .a11y_alt("Host list");
    for (host, meta, user) in rows_model {
        let shown_user = if user.is_empty() {
            "—".to_string()
        } else {
            user
        };
        let last_use = last_use_label(meta.last_used_at);
        let favorite_state = if meta.favorite {
            "favorite"
        } else {
            "not a favorite"
        };
        let row_label = format!(
            "{}, user {}, last use {}, {}",
            host.alias, shown_user, last_use, favorite_state
        );
        let alias = host.alias.clone();
        let select_name = format!("Select {alias}");
        let tags_for_select = meta.tags.join(", ");
        let alias_for_edit = alias.clone();
        let alias_for_delete = alias.clone();
        let alias_for_connect = alias.clone();
        let connect_label = format!("Connect {alias}");
        rows = rows.child(
            rect()
                .width(Size::fill())
                .padding(Gaps::new(4., 0., 6., 0.))
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_alt(row_label)
                .a11y_focusable(true)
                .child(label().text(host.alias.clone()).color(TEXT).font_size(14.))
                .child(label().text(shown_user).color(MUTED).font_size(12.))
                .child(
                    label()
                        .text(format!("Last use {}", last_use))
                        .color(MUTED)
                        .font_size(12.),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press({
                            let alias = alias.clone();
                            move |_| {
                                state.selected_alias.set(Some(alias.clone()));
                                state.tag_draft.set(tags_for_select.clone());
                            }
                        })
                        .child(label().text(select_name).color(TEXT).font_size(12.)),
                )
                .child(
                    Button::new()
                        .flat()
                        .on_press({
                            let alias = alias.clone();
                            move |_| {
                                persist_metadata(state, |store| {
                                    let entry = store.host_mut(&alias);
                                    entry.favorite = !entry.favorite;
                                });
                            }
                        })
                        .child(
                            label()
                                .text("Favorite")
                                .color(if meta.favorite { ACCENT } else { MUTED })
                                .font_size(14.),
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
                                            state,
                                            open_session,
                                            session_error,
                                            terminal_id,
                                            &alias_for_connect,
                                        );
                                    })
                                    .child(label().text("Connect").color(ACCENT).font_size(12.)),
                            ),
                        )
                        .child(
                            Button::new()
                                .flat()
                                .on_press(move |_| {
                                    open_edit(state.editor, alias_for_edit.clone());
                                })
                                .child(label().text("Edit").color(ACCENT).font_size(12.)),
                        )
                        .child(
                            Button::new()
                                .flat()
                                .on_press(move |_| {
                                    delete_listed_host(state.editor, alias_for_delete.clone());
                                })
                                .child(label().text("Delete").color(ACCENT).font_size(12.)),
                        ),
                ),
        );
    }
    rows
}

fn persist_metadata(mut state: WindowState, update: impl FnOnce(&mut HostMetadataStore)) {
    let startup = GlobalContexts::get().get_context::<StartupData>();
    if !startup.metadata_writable {
        state
            .save_error
            .set(Some("The host metadata could not be saved.".to_string()));
        return;
    }
    let mut next = state.metadata.read().clone();
    update(&mut next);
    match save_metadata(&startup.data_dir, &next) {
        Ok(()) => {
            state.metadata.set(next);
            state.save_error.set(None);
        }
        Err(message) => state.save_error.set(Some(message)),
    }
}

fn host_organization(state: WindowState) -> impl IntoElement {
    let store = state.metadata.read().clone();
    let selected = state.selected_alias.read().clone();
    let mut panel = rect()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 8., 10.))
        .child(label().text("Default user").color(MUTED).font_size(12.))
        .child(
            Input::new(state.default_user_draft)
                .placeholder("Default user")
                .width(Size::fill()),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let user = state.default_user_draft.read().trim().to_string();
                    persist_metadata(state, |store| {
                        store.default_user = user;
                    });
                })
                .child(label().text("Save default user").color(TEXT).font_size(12.)),
        );

    let Some(alias) = selected else {
        return panel.child(
            label()
                .text("Select a host to organize it.")
                .color(MUTED)
                .font_size(12.),
        );
    };
    let meta = store.host(&alias);
    let policy = meta.host_key_policy;
    panel = panel
        .child(
            label()
                .text(format!("Organize {alias}"))
                .color(TEXT)
                .font_size(12.),
        )
        .child(
            Input::new(state.tag_draft)
                .placeholder("Host tags")
                .width(Size::fill()),
        )
        .child(
            Button::new()
                .flat()
                .on_press({
                    let alias = alias.clone();
                    move |_| {
                        let jump = state.metadata.read().host(&alias).is_jump_host;
                        let tags = sync_jump_host_tag(&parse_tag_draft(&state.tag_draft.read()), jump);
                        persist_metadata(state, |store| {
                            store.host_mut(&alias).tags = tags;
                        });
                    }
                })
                .child(label().text("Save tags").color(TEXT).font_size(12.)),
        )
        .child(
            Button::new()
                .flat()
                .on_press({
                    let alias = alias.clone();
                    move |_| {
                        persist_metadata(state, |store| {
                            let entry = store.host_mut(&alias);
                            entry.is_jump_host = !entry.is_jump_host;
                            entry.tags = sync_jump_host_tag(&entry.tags, entry.is_jump_host);
                        });
                    }
                })
                .child(
                    label()
                        .text(format!("Jump host {alias}"))
                        .color(if meta.is_jump_host { ACCENT } else { MUTED })
                        .font_size(12.),
                ),
        )
        .child(
            label()
                .text(format!("Host-key policy {}", policy.label()))
                .color(MUTED)
                .font_size(12.),
        )
        .child(policy_button(
            format!("Host-key ask {alias}"),
            alias.clone(),
            HostKeyPolicy::Ask,
            state,
        ))
        .child(policy_button(
            format!("Host-key accept-new {alias}"),
            alias,
            HostKeyPolicy::AcceptNew,
            state,
        ));
    panel
}

fn policy_button(
    name: String,
    alias: String,
    policy: HostKeyPolicy,
    state: WindowState,
) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| {
            persist_metadata(state, |store| {
                store.host_mut(&alias).host_key_policy = policy;
            });
        })
        .child(label().text(name).color(TEXT).font_size(12.))
}

fn view_manager(mut state: WindowState) -> impl IntoElement {
    let open = *state.view_editor_open.read();
    let draft = state.view_draft.read().clone();
    let mut panel = rect()
        .width(Size::fill())
        .padding(Gaps::new(0., 10., 10., 10.))
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let draft = ViewDraft::default();
                    state.view_name.set(String::new());
                    state.view_value.set(String::new());
                    state.view_draft.set(draft);
                    state.view_editor_open.set(true);
                })
                .child(label().text("New view").color(TEXT).font_size(12.)),
        )
        .child(
            Button::new()
                .flat()
                .on_press(move |_| {
                    let views = state.saved_views.read().clone();
                    let current = state.selected_view.read().clone();
                    if let Some(view) = views.iter().find(|view| view.name == current) {
                        let rule = view.filter_group.rules.first();
                        let sort = view.sort_rules.first();
                        let draft = ViewDraft {
                            id: Some(view.id.clone()),
                            name: view.name.clone(),
                            field: rule
                                .map(|rule| rule.field.clone())
                                .unwrap_or_else(|| "host".to_string()),
                            operator: rule
                                .map(|rule| rule.operator.clone())
                                .unwrap_or_else(|| "contains".to_string()),
                            value: rule.map(|rule| rule.value.clone()).unwrap_or_default(),
                            sort_field: sort
                                .map(|sort| sort.field.clone())
                                .unwrap_or_else(|| "host".to_string()),
                            sort_direction: sort
                                .map(|sort| sort.direction.clone())
                                .unwrap_or_else(|| "asc".to_string()),
                        };
                        state.view_name.set(draft.name.clone());
                        state.view_value.set(draft.value.clone());
                        state.view_draft.set(draft);
                        state.view_editor_open.set(true);
                    }
                })
                .child(label().text("Edit view").color(TEXT).font_size(12.)),
        );

    if open {
        panel = panel
            .child(
                Input::new(state.view_name)
                    .placeholder("View name")
                    .width(Size::fill()),
            )
            .child(
                label()
                    .text(format!("Filter field {}", draft.field))
                    .color(MUTED)
                    .font_size(12.),
            )
            .child(cycle_button("Filter field", state.view_draft, CycleKind::Field))
            .child(
                label()
                    .text(format!("Filter operator {}", draft.operator))
                    .color(MUTED)
                    .font_size(12.),
            )
            .child(cycle_button(
                "Filter operator",
                state.view_draft,
                CycleKind::Operator,
            ))
            .child(
                Input::new(state.view_value)
                    .placeholder("Filter value")
                    .width(Size::fill()),
            )
            .child(
                label()
                    .text(format!(
                        "Sort {} {}",
                        draft.sort_field, draft.sort_direction
                    ))
                    .color(MUTED)
                    .font_size(12.),
            )
            .child(cycle_button(
                "Sort field",
                state.view_draft,
                CycleKind::SortField,
            ))
            .child(cycle_button(
                "Sort direction",
                state.view_draft,
                CycleKind::SortDirection,
            ))
            .child(
                Button::new()
                    .flat()
                    .on_press(move |_| save_view_draft(state))
                    .child(label().text("Save view").color(TEXT).font_size(12.)),
            );
    }

    panel
        .child(
            Button::new()
                .flat()
                .on_press(move |_| delete_selected_view(state))
                .child(label().text("Delete view").color(TEXT).font_size(12.)),
        )
        .child(reorder_button("Move view up", -1, state))
        .child(reorder_button("Move view down", 1, state))
}

fn save_view_draft(mut state: WindowState) {
    let mut draft = state.view_draft.read().clone();
    draft.name = state.view_name.read().trim().to_string();
    draft.value = state.view_value.read().clone();
    if draft.name.is_empty() || draft.name == "All" || draft.name == "Favorites" {
        state
            .save_error
            .set(Some("A view name is required.".to_string()));
        return;
    }
    let startup = GlobalContexts::get().get_context::<StartupData>();
    if !startup.views_writable {
        state
            .save_error
            .set(Some("The host-list views could not be saved.".to_string()));
        return;
    }
    let now = now_secs();
    let mut views = state.saved_views.read().clone();
    let id = draft
        .id
        .clone()
        .unwrap_or_else(|| format!("view-{now}-{}", views.len()));
    let rules = if draft.value.trim().is_empty() {
        Vec::new()
    } else {
        vec![FilterRule {
            id: format!("{id}-rule"),
            field: draft.field.clone(),
            operator: draft.operator.clone(),
            value: draft.value.clone(),
        }]
    };
    let existing = views.iter().find(|view| view.id == id).cloned();
    let profile = ViewProfile {
        id: id.clone(),
        name: draft.name.clone(),
        order: existing
            .as_ref()
            .map(|view| view.order)
            .unwrap_or(views.len() as i64),
        filter_group: views::FilterGroup {
            id: format!("{id}-group"),
            mode: "and".to_string(),
            rules,
            groups: Vec::new(),
        },
        sort_rules: vec![SortRule {
            field: draft.sort_field.clone(),
            direction: draft.sort_direction.clone(),
        }],
        created_at: existing.as_ref().map(|view| view.created_at).unwrap_or(now),
        updated_at: now,
    };
    if let Some(index) = views.iter().position(|view| view.id == id) {
        views[index] = profile;
    } else {
        views.push(profile);
    }
    match save_views(&startup.data_dir, &views) {
        Ok(()) => {
            state.saved_views.set(views);
            state.selected_view.set(draft.name.clone());
            state.view_draft.set(draft);
            state.save_error.set(None);
        }
        Err(message) => state.save_error.set(Some(message)),
    }
}

fn delete_selected_view(mut state: WindowState) {
    let startup = GlobalContexts::get().get_context::<StartupData>();
    if !startup.views_writable {
        state
            .save_error
            .set(Some("The host-list views could not be saved.".to_string()));
        return;
    }
    let current = state.selected_view.read().clone();
    let mut views = state.saved_views.read().clone();
    let Some(index) = views.iter().position(|view| view.name == current) else {
        return;
    };
    views.remove(index);
    for (order, view) in views.iter_mut().enumerate() {
        view.order = order as i64;
    }
    match save_views(&startup.data_dir, &views) {
        Ok(()) => {
            state.saved_views.set(views);
            state.selected_view.set("All".to_string());
            state.view_editor_open.set(false);
            state.save_error.set(None);
        }
        Err(message) => state.save_error.set(Some(message)),
    }
}

#[derive(Clone, Copy)]
enum CycleKind {
    Field,
    Operator,
    SortField,
    SortDirection,
}

fn cycle_button(name: &'static str, mut view_draft: State<ViewDraft>, kind: CycleKind) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| {
            let mut draft = view_draft.read().clone();
            match kind {
                CycleKind::Field => {
                    draft.field = next_choice(
                        &draft.field,
                        &[
                            "host", "hostName", "user", "port", "status", "favorite", "recent",
                            "tag",
                        ],
                    );
                }
                CycleKind::Operator => {
                    draft.operator = next_choice(
                        &draft.operator,
                        &[
                            "contains",
                            "equals",
                            "not_equals",
                            "starts_with",
                            "ends_with",
                            "in",
                        ],
                    );
                }
                CycleKind::SortField => {
                    draft.sort_field = next_choice(
                        &draft.sort_field,
                        &[
                            "host",
                            "hostName",
                            "user",
                            "port",
                            "lastUsedAt",
                            "status",
                            "favorite",
                        ],
                    );
                }
                CycleKind::SortDirection => {
                    draft.sort_direction = if draft.sort_direction == "asc" {
                        "desc".to_string()
                    } else {
                        "asc".to_string()
                    };
                }
            }
            view_draft.set(draft);
        })
        .child(label().text(name).color(TEXT).font_size(12.))
}

fn next_choice(current: &str, choices: &[&str]) -> String {
    let index = choices
        .iter()
        .position(|choice| *choice == current)
        .unwrap_or(0);
    choices[(index + 1) % choices.len()].to_string()
}

fn reorder_button(name: &'static str, delta: i64, mut state: WindowState) -> impl IntoElement {
    Button::new()
        .flat()
        .on_press(move |_| {
            let startup = GlobalContexts::get().get_context::<StartupData>();
            if !startup.views_writable {
                state
                    .save_error
                    .set(Some("The host-list views could not be saved.".to_string()));
                return;
            }
            let current = state.selected_view.read().clone();
            let mut views = state.saved_views.read().clone();
            views.sort_by_key(|view| view.order);
            let Some(index) = views.iter().position(|view| view.name == current) else {
                return;
            };
            let target = index as i64 + delta;
            if target < 0 || target >= views.len() as i64 {
                return;
            }
            views.swap(index, target as usize);
            for (order, view) in views.iter_mut().enumerate() {
                view.order = order as i64;
            }
            match save_views(&startup.data_dir, &views) {
                Ok(()) => {
                    state.saved_views.set(views);
                    state.save_error.set(None);
                }
                Err(message) => state.save_error.set(Some(message)),
            }
        })
        .child(label().text(name).color(TEXT).font_size(12.))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn connect_saved_host(
    state: WindowState,
    mut open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
    alias: &str,
) {
    let mut editor = state.editor;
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
            let alias = alias.to_string();
            persist_metadata(state, |store| {
                store.host_mut(&alias).last_used_at = Some(now_secs());
            });
        }
        Err(message) => {
            open_session.set(None);
            session_error.set(Some(message));
        }
    }
}

fn start_local_session(
    mut editor: EditorState,
    mut open_session: State<Option<OpenSession>>,
    mut session_error: State<Option<String>>,
    terminal_id: TerminalId,
) {
    editor.pane.set(EditorPane::Workspace);
    editor.show_side_panel.set(false);
    match open_local_session(terminal_id) {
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

fn open_local_session(terminal_id: TerminalId) -> Result<OpenSession, String> {
    let backend = prepare_local_session()?;
    let transcript = backend.transcript();
    let handle = TerminalHandle::new(terminal_id, backend, None)
        .map_err(|_| "The local shell could not be started.".to_string())?;
    Ok(OpenSession {
        alias: "Local session".to_string(),
        handle,
        transcript,
    })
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
        alias: title,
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
            rect()
                .expanded()
                .padding(Gaps::new(12., 0., 0., 12.))
                .child(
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
    let view = load_identity_view();
    editor.action_error.set(view.error.clone());
    editor.identity.set(view);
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
