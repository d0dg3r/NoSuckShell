mod hosts;
mod metadata;
mod session;
mod ssh_edit;
mod views;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freya::prelude::*;
use freya::terminal::{Terminal, TerminalHandle, TerminalId};
use hosts::{load_host_list, HostList, ListedHost};
use metadata::{
    last_use_label, load_metadata, parse_tag_draft, save_metadata, sync_jump_host_tag, HostKeyPolicy,
    HostMetadata, HostMetadataStore,
};
use session::{host_key_changed, host_key_question_waiting, prepare_session};
use ssh_edit::HostFields;
use views::{
    compare_rows, default_all_order, display_user, evaluate_group, host_matches_search, load_views,
    save_views, FilterRule, HostRow, SortRule, ViewProfile,
};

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
    alias: String,
    handle: TerminalHandle,
    transcript: Arc<Mutex<String>>,
}

fn main() {
    let dir = next_data_dir();
    let error = match fs::create_dir_all(&dir) {
        Ok(()) => None,
        Err(_) => Some("The NoSuckShell Next data directory could not be created.".to_string()),
    };
    let host_list = load_host_list();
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
}

fn app() -> impl IntoElement {
    use_init_theme(dark_theme);

    let window = Platform::get().current_window();
    let root_size = *window.root_size.read();
    let narrow = root_size.width < NARROW_BREAKPOINT;
    let startup_data = GlobalContexts::get().get_context::<StartupData>();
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
                side_panel(state, open_session, session_error, terminal_id).into_element()
            } else {
                workspace_pane(editor, open_session).into_element()
            })
    } else {
        rect()
            .horizontal()
            .expanded()
            .child(side_panel(state, open_session, session_error, terminal_id))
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
        .or(state.save_error.read().clone())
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
    state: WindowState,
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
            ScrollView::new().height(Size::flex(1.)).child(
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
                                Button::new()
                                    .flat()
                                    .on_press(move |_| open_add(state.editor))
                                    .child(label().text("Add host").color(ACCENT).font_size(12.)),
                            ),
                    )
                    .child(
                        rect().padding(Gaps::new(0., 10., 8., 10.)).child(
                            Button::new()
                                .flat()
                                .on_press(move |_| open_raw(state.editor))
                                .child(
                                    label()
                                        .text("Edit SSH config")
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
            ),
        )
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
            session_error.set(None);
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
