use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn hyprland_clients() -> Vec<serde_json::Value> {
    let output = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .expect("hyprctl clients");
    serde_json::from_slice(&output.stdout).expect("hyprctl clients json")
}

fn window_for_pid(pid: u32) -> Option<serde_json::Value> {
    hyprland_clients()
        .into_iter()
        .find(|client| client.get("pid").and_then(|v| v.as_u64()) == Some(u64::from(pid)))
}

fn wait_for_window(pid: u32) -> serde_json::Value {
    let mut found = None;
    let opened = wait_until(Duration::from_secs(12), || {
        found = window_for_pid(pid);
        found
            .as_ref()
            .and_then(|client| client.get("title").and_then(|v| v.as_str()))
            == Some("NoSuckShell Next")
    });
    assert!(opened, "NoSuckShell Next window is open");
    found.expect("window")
}

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-organize-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-organize-{pid}-padded.png"));
    let pad = Command::new("magick")
        .args([
            shot.to_str().unwrap(),
            "-bordercolor",
            "white",
            "-border",
            "40",
            padded.to_str().unwrap(),
        ])
        .status()
        .expect("pad the window capture");
    assert!(pad.success() && padded.is_file(), "pad the window capture");
    let ocr = Command::new("tesseract")
        .args([padded.to_str().unwrap(), "stdout", "--psm", "6"])
        .output()
        .expect("tesseract");
    String::from_utf8_lossy(&ocr.stdout).into_owned()
}

fn visible_text(pid: u32) -> String {
    window_text(pid)
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

struct IsolatedHome {
    root: tempfile::TempDir,
}

impl IsolatedHome {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp home");
        fs::create_dir_all(root.path().join(".local/share")).expect("data home");
        fs::create_dir_all(root.path().join(".ssh")).expect("ssh directory");
        Self { root }
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn data_home(&self) -> PathBuf {
        self.path().join(".local/share")
    }

    fn next_dir(&self) -> PathBuf {
        self.data_home().join("NoSuckShell Next")
    }

    fn ssh_dir(&self) -> PathBuf {
        self.path().join(".ssh")
    }

    fn write_ssh_config(&self, contents: &str) {
        fs::write(self.ssh_dir().join("config"), contents).expect("ssh config");
    }

    fn metadata_path(&self) -> PathBuf {
        self.next_dir().join("host-metadata.json")
    }

    fn views_path(&self) -> PathBuf {
        self.next_dir().join("host-list-views.json")
    }
}

struct RunningApp {
    child: Child,
    home: IsolatedHome,
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_app(home: IsolatedHome) -> RunningApp {
    let child = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"))
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start nosuckshell-next");
    RunningApp { child, home }
}

fn wait_until(timeout: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if ready() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    ready()
}

struct AccessibilitySession {
    previous: bool,
}

impl AccessibilitySession {
    fn enable() -> Self {
        let previous = accessibility_enabled();
        set_accessibility_enabled(true);
        Self { previous }
    }
}

impl Drop for AccessibilitySession {
    fn drop(&mut self) {
        set_accessibility_enabled(self.previous);
    }
}

fn accessibility_enabled() -> bool {
    let output = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.a11y.Bus",
            "--object-path",
            "/org/a11y/bus",
            "--method",
            "org.freedesktop.DBus.Properties.Get",
            "org.a11y.Status",
            "IsEnabled",
        ])
        .output()
        .expect("read accessibility status");
    String::from_utf8_lossy(&output.stdout).contains("true")
}

fn set_accessibility_enabled(enabled: bool) {
    let value = if enabled { "<true>" } else { "<false>" };
    let status = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.a11y.Bus",
            "--object-path",
            "/org/a11y/bus",
            "--method",
            "org.freedesktop.DBus.Properties.Set",
            "org.a11y.Status",
            "IsEnabled",
            value,
        ])
        .stdout(Stdio::null())
        .status()
        .expect("set accessibility status");
    assert!(status.success(), "set accessibility status");
}

fn accessibility_tree(pid: u32) -> String {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def walk(node, depth, out):
    if node is None or depth > 28:
        return
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return
    out.append(f"{role}:{name}")
    try:
        count = node.get_child_count()
    except Exception:
        return
    for index in range(count):
        try:
            walk(node.get_child_at_index(index), depth + 1, out)
        except Exception:
            continue

desktop = Atspi.get_desktop(0)
found = []
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is None:
        continue
    try:
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        walk(app, 0, found)
print("\n".join(found))
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("read the accessibility tree");
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn click_named(pid: u32, role: &str, name: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
role = sys.argv[2]
name = sys.argv[3]
Atspi.init()

def find(node):
    if node is None:
        return None
    try:
        node_role = node.get_role_name() or ""
        node_name = node.get_name() or ""
    except Exception:
        return None
    if node_role == role and node_name == name:
        return node
    try:
        count = node.get_child_count()
    except Exception:
        return None
    for index in range(count):
        try:
            found = find(node.get_child_at_index(index))
        except Exception:
            continue
        if found is not None:
            return found
    return None

desktop = Atspi.get_desktop(0)
app = None
for index in range(desktop.get_child_count()):
    candidate = desktop.get_child_at_index(index)
    if candidate is None:
        continue
    try:
        app_pid = candidate.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        app = candidate
        break
if app is None:
    raise SystemExit("app not found")
node = find(app)
if node is None:
    raise SystemExit("control not found")
if node.get_n_actions() < 1 or not node.do_action(0):
    raise SystemExit("click failed")
"#;
    let clicked = wait_until(Duration::from_secs(8), || {
        Command::new("python3")
            .args(["-c", script, &pid.to_string(), role, name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    });
    assert!(
        clicked,
        "click {role} named {name}, tree:\n{}",
        accessibility_tree(pid)
    );
}

fn click_favorite(pid: u32, alias: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
alias = sys.argv[2]
Atspi.init()

def find_app():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        candidate = desktop.get_child_at_index(index)
        if candidate is None:
            continue
        try:
            if candidate.get_process_id() == pid:
                return candidate
        except Exception:
            continue
    return None

def find_row(node):
    if node is None:
        return None
    try:
        role = node.get_role_name() or ""
        name = node.get_name() or ""
    except Exception:
        return None
    if role == "list item" and (name == alias or name.startswith(alias + ",")):
        return node
    try:
        count = node.get_child_count()
    except Exception:
        return None
    for index in range(count):
        try:
            found = find_row(node.get_child_at_index(index))
        except Exception:
            continue
        if found is not None:
            return found
    return None

def find_favorite(node):
    if node is None:
        return None
    try:
        role = node.get_role_name() or ""
        name = node.get_name() or ""
    except Exception:
        return None
    if role == "button" and name == "Favorite":
        return node
    try:
        count = node.get_child_count()
    except Exception:
        return None
    for index in range(count):
        try:
            found = find_favorite(node.get_child_at_index(index))
        except Exception:
            continue
        if found is not None:
            return found
    return None

app = find_app()
if app is None:
    raise SystemExit("app not found")
row = find_row(app)
if row is None:
    raise SystemExit("host row not found")
node = find_favorite(row)
if node is None:
    raise SystemExit("favorite control not found")
if node.get_n_actions() < 1 or not node.do_action(0):
    raise SystemExit("click failed")
"#;
    let clicked = wait_until(Duration::from_secs(8), || {
        Command::new("python3")
            .args(["-c", script, &pid.to_string(), alias])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    });
    assert!(
        clicked,
        "mark {alias} as a favorite, tree:\n{}",
        accessibility_tree(pid)
    );
}

fn metadata_json(home: &IsolatedHome) -> Option<serde_json::Value> {
    let raw = fs::read_to_string(home.metadata_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

fn views_json(home: &IsolatedHome) -> Option<serde_json::Value> {
    let raw = fs::read_to_string(home.views_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

fn focus_window(pid: u32) {
    let window = wait_for_window(pid);
    let address = window
        .get("address")
        .and_then(|v| v.as_str())
        .expect("address");
    let status = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.focus({{ window = 'address:{address}' }})"),
        ])
        .status()
        .expect("focus window");
    assert!(status.success(), "focus the NoSuckShell Next window");
}

fn focus_entry(pid: u32, name: &str) -> bool {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
name = sys.argv[2]
Atspi.init()

def find(node):
    if node is None:
        return None
    try:
        role = node.get_role_name() or ""
        node_name = node.get_name() or ""
    except Exception:
        return None
    if role == "entry" and node_name == name:
        return node
    try:
        count = node.get_child_count()
    except Exception:
        return None
    for index in range(count):
        try:
            found = find(node.get_child_at_index(index))
        except Exception:
            continue
        if found is not None:
            return found
    return None

desktop = Atspi.get_desktop(0)
app = None
for index in range(desktop.get_child_count()):
    candidate = desktop.get_child_at_index(index)
    if candidate is None:
        continue
    try:
        if candidate.get_process_id() == pid:
            app = candidate
            break
    except Exception:
        continue
if app is None:
    raise SystemExit("app not found")
node = find(app)
if node is None or not node.grab_focus():
    raise SystemExit("entry not focused")
"#;
    Command::new("python3")
        .args(["-c", script, &pid.to_string(), name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn type_into(pid: u32, name: &str, text: &str) {
    focus_window(pid);
    let focused = wait_until(Duration::from_secs(8), || focus_entry(pid, name));
    assert!(
        focused,
        "focus the {name} field, tree:\n{}",
        accessibility_tree(pid)
    );
    thread::sleep(Duration::from_millis(150));
    let selected = Command::new("wtype")
        .args(["-M", "ctrl", "-k", "a", "-m", "ctrl"])
        .status()
        .expect("select the field text");
    assert!(selected.success(), "select the {name} field text");
    if text.is_empty() {
        let cleared = Command::new("wtype")
            .args(["-k", "BackSpace"])
            .status()
            .expect("clear the field");
        assert!(cleared.success(), "clear the {name} field");
    } else {
        let typed = Command::new("wtype")
            .arg(text)
            .status()
            .expect("type into the field");
        assert!(typed.success(), "type into the {name} field");
    }
    thread::sleep(Duration::from_millis(250));
}

fn listed_aliases(pid: u32) -> Vec<String> {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def walk(node, out):
    if node is None:
        return
    try:
        role = node.get_role_name() or ""
        name = node.get_name() or ""
    except Exception:
        return
    if role == "list item" and name:
        out.append(name.split(",", 1)[0])
    try:
        count = node.get_child_count()
    except Exception:
        return
    for index in range(count):
        try:
            walk(node.get_child_at_index(index), out)
        except Exception:
            continue

desktop = Atspi.get_desktop(0)
found = []
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is None:
        continue
    try:
        if app.get_process_id() == pid:
            walk(app, found)
    except Exception:
        continue
print("\n".join(found))
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("read listed hosts");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn wait_for_aliases(pid: u32, expected: &[&str]) -> Vec<String> {
    let mut aliases = Vec::new();
    let matched = wait_until(Duration::from_secs(6), || {
        aliases = listed_aliases(pid);
        aliases == expected
    });
    assert!(
        matched,
        "host list shows {expected:?}, got {aliases:?}, tree:\n{}",
        accessibility_tree(pid)
    );
    aliases
}

fn tree_contains(pid: u32, needle: &str) -> bool {
    accessibility_tree(pid).contains(needle)
}

#[test]
fn marking_a_favorite_saves_at_once_and_leaves_the_ssh_config_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let config = "Host harbor\n  User deploy\n";
    home.write_ssh_config(config);
    let old_metadata = home.ssh_dir().join("nosuckshell.metadata.json");
    fs::write(&old_metadata, "{\"defaultUser\":\"legacy\",\"hosts\":{}}\n").expect("old metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("harbor")
    });
    assert!(listed, "the host is listed before the favorite is marked, got: {text}");

    click_favorite(pid, "harbor");

    let saved = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| {
                value
                    .get("hosts")
                    .and_then(|hosts| hosts.get("harbor"))
                    .and_then(|host| host.get("favorite"))
                    .and_then(|favorite| favorite.as_bool())
            })
            == Some(true)
    });
    assert!(
        saved,
        "marking a favorite saves at once in the NoSuckShell Next data directory, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("config")).unwrap(),
        config,
        "marking a favorite leaves the SSH config unchanged"
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("nosuckshell.metadata.json")).unwrap(),
        "{\"defaultUser\":\"legacy\",\"hosts\":{}}\n",
        "the old host metadata file stays unchanged"
    );
}

#[test]
fn the_favorites_view_shows_only_favorites() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\nHost quay\n  User ops\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("harbor") && text.contains("quay")
    });
    assert!(listed, "both hosts appear before Favorites is selected, got: {text}");

    click_favorite(pid, "harbor");
    let saved = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| {
                value
                    .get("hosts")
                    .and_then(|hosts| hosts.get("harbor"))
                    .and_then(|host| host.get("favorite"))
                    .and_then(|favorite| favorite.as_bool())
            })
            == Some(true)
    });
    assert!(saved, "the favorite is saved before the Favorites view is opened");

    click_named(pid, "button", "Favorites");
    let mut favorites_text = String::new();
    let only_favorites = wait_until(Duration::from_secs(6), || {
        favorites_text = visible_text(pid);
        favorites_text.contains("harbor") && !favorites_text.contains("quay")
    });
    assert!(
        only_favorites,
        "the Favorites view shows only favorites, got: {favorites_text}"
    );
}

#[test]
fn search_filters_the_host_list_and_reset_shows_the_hosts_again() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config(
        "Host harbor\n  HostName harbor.example\n  User deploy\nHost quay\n  HostName quay.example\n  User ops\n",
    );

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "quay"]);

    type_into(pid, "Search hosts", "quay.example");
    wait_for_aliases(pid, &["quay"]);

    type_into(pid, "quay.example", "deploy");
    wait_for_aliases(pid, &["harbor"]);

    click_named(pid, "button", "Reset");
    wait_for_aliases(pid, &["harbor", "quay"]);
}

#[test]
fn tag_and_port_filters_narrow_the_host_list() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n  Port 2222\nHost quay\n  User ops\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.metadata_path(),
        r#"{"defaultUser":"","hosts":{"harbor":{"favorite":false,"tags":["Edge"],"lastUsedAt":null,"isJumpHost":false,"strictHostKeyPolicy":"ask"}}}"#,
    )
    .expect("host metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "quay"]);

    type_into(pid, "Tag filter", "edge");
    wait_for_aliases(pid, &["harbor"]);

    click_named(pid, "button", "Reset");
    wait_for_aliases(pid, &["harbor", "quay"]);

    type_into(pid, "Port filter", "2222");
    wait_for_aliases(pid, &["harbor"]);
}

#[test]
fn a_custom_view_can_filter_and_sort_and_deleting_it_shows_all_again() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let config = "Host harbor\n  User deploy\nHost quay\n  User ops\nHost pier\n  User ops\n";
    home.write_ssh_config(config);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "pier", "quay"]);

    click_named(pid, "button", "New view");
    type_into(pid, "View name", "Ops hosts");
    type_into(pid, "Filter value", "ops");
    click_named(pid, "button", "Filter field");
    click_named(pid, "button", "Filter field");
    click_named(pid, "button", "Sort direction");
    click_named(pid, "button", "Save view");

    let saved = wait_until(Duration::from_secs(6), || {
        views_json(&app.home)
            .and_then(|value| value.as_array().cloned())
            .is_some_and(|views| views.iter().any(|view| view.get("name") == Some(&serde_json::json!("Ops hosts"))))
    });
    assert!(
        saved,
        "saving a custom view writes the NoSuckShell Next views file, file: {:?}",
        fs::read_to_string(app.home.views_path()).ok()
    );
    wait_for_aliases(pid, &["quay", "pier"]);

    click_named(pid, "button", "Delete view");
    wait_for_aliases(pid, &["harbor", "pier", "quay"]);
    assert!(
        tree_contains(pid, "button:All"),
        "deleting the selected view shows All again, tree:\n{}",
        accessibility_tree(pid)
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("config")).unwrap(),
        config,
        "saving a host-list view leaves the SSH config unchanged"
    );
}

#[test]
fn an_empty_view_name_is_rejected_and_a_saved_view_can_be_edited_and_reordered() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\nHost quay\n  User ops\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "quay"]);

    click_named(pid, "button", "New view");
    click_named(pid, "button", "Save view");
    let rejected = wait_until(Duration::from_secs(4), || {
        tree_contains(pid, "A view name is required.")
    });
    assert!(
        rejected,
        "an empty view name is rejected, tree:\n{}",
        accessibility_tree(pid)
    );
    assert!(
        !app.home.views_path().exists()
            || views_json(&app.home)
                .and_then(|value| value.as_array().map(|views| views.is_empty()))
                .unwrap_or(false),
        "an empty view name does not save a view"
    );

    type_into(pid, "View name", "Harbor view");
    type_into(pid, "Filter value", "harbor");
    click_named(pid, "button", "Save view");
    wait_for_aliases(pid, &["harbor"]);

    click_named(pid, "button", "New view");
    type_into(pid, "View name", "Quay view");
    type_into(pid, "Filter value", "quay");
    click_named(pid, "button", "Save view");
    wait_for_aliases(pid, &["quay"]);

    click_named(pid, "button", "Harbor view");
    click_named(pid, "button", "Edit view");
    type_into(pid, "Harbor view", "Harbor hosts");
    click_named(pid, "button", "Save view");
    let renamed = wait_until(Duration::from_secs(6), || tree_contains(pid, "button:Harbor hosts"));
    assert!(
        renamed,
        "editing a view saves the new name, tree:\n{}",
        accessibility_tree(pid)
    );

    click_named(pid, "button", "Quay view");
    click_named(pid, "button", "Move view up");
    let reordered = wait_until(Duration::from_secs(6), || {
        views_json(&app.home)
            .and_then(|value| value.as_array().cloned())
            .is_some_and(|views| {
                views.first().and_then(|view| view.get("name")) == Some(&serde_json::json!("Quay view"))
            })
    });
    assert!(
        reordered,
        "moving a view up changes the saved view order, file: {:?}",
        fs::read_to_string(app.home.views_path()).ok()
    );
}

#[test]
fn organizing_a_host_leaves_the_ssh_config_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let config = "Host harbor\n  User deploy\nHost bare\n";
    home.write_ssh_config(config);
    let old_views = home.ssh_dir().join("nosuckshell.views.json");
    fs::write(&old_views, "[]\n").expect("old views");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["bare", "harbor"]);

    click_named(pid, "button", "Select harbor");
    let default_ask = wait_until(Duration::from_secs(4), || {
        tree_contains(pid, "Host-key policy Ask")
    });
    assert!(
        default_ask,
        "the default host-key policy is ask, tree:\n{}",
        accessibility_tree(pid)
    );

    type_into(pid, "Host tags", " Prod, prod, ");
    click_named(pid, "button", "Save tags");
    let tags_saved = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| value.get("hosts")?.get("harbor")?.get("tags").cloned())
            == Some(serde_json::json!(["Prod"]))
    });
    assert!(
        tags_saved,
        "empty and duplicate tags are dropped and saved names are sorted, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );

    click_named(pid, "button", "Connected");
    wait_for_aliases(pid, &[]);
    click_named(pid, "button", "Disconnected");
    wait_for_aliases(pid, &["bare", "harbor"]);
    click_named(pid, "button", "Reset");
    wait_for_aliases(pid, &["bare", "harbor"]);

    click_named(pid, "button", "Jump host harbor");
    let jumped = wait_until(Duration::from_secs(6), || {
        let Some(host) = metadata_json(&app.home).and_then(|value| value.get("hosts")?.get("harbor").cloned())
        else {
            return false;
        };
        host.get("isJumpHost") == Some(&serde_json::json!(true))
            && host.get("tags") == Some(&serde_json::json!(["jumphost", "Prod"]))
    });
    assert!(
        jumped,
        "the jump-host mark sets the jumphost tag, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    click_named(pid, "button", "Jump host harbor");
    let cleared = wait_until(Duration::from_secs(6), || {
        let Some(host) = metadata_json(&app.home).and_then(|value| value.get("hosts")?.get("harbor").cloned())
        else {
            return false;
        };
        host.get("isJumpHost") == Some(&serde_json::json!(false))
            && host.get("tags") == Some(&serde_json::json!(["Prod"]))
    });
    assert!(
        cleared,
        "clearing the jump-host mark clears the jumphost tag, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );

    click_named(pid, "button", "Host-key accept-new harbor");
    let policy = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| {
                value
                    .get("hosts")?
                    .get("harbor")?
                    .get("strictHostKeyPolicy")
                    .cloned()
            })
            == Some(serde_json::json!("accept-new"))
    });
    assert!(
        policy,
        "the host-key policy can be set to accept-new, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );

    type_into(pid, "Default user", "ops");
    click_named(pid, "button", "Save default user");
    let default_user = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home).and_then(|value| value.get("defaultUser").cloned())
            == Some(serde_json::json!("ops"))
    });
    assert!(
        default_user,
        "the default user is saved in host metadata, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    let bare_uses_default = wait_until(Duration::from_secs(4), || {
        accessibility_tree(pid).contains("label:ops")
    });
    assert!(
        bare_uses_default,
        "a host without a user shows the default user, tree:\n{}",
        accessibility_tree(pid)
    );

    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("config")).unwrap(),
        config,
        "changing tags, the jump-host mark, the host-key policy, or the default user leaves the SSH config unchanged"
    );
    assert_eq!(
        fs::read_to_string(&old_views).unwrap(),
        "[]\n",
        "the old host-list views file stays unchanged"
    );
}

#[test]
fn a_stored_host_key_policy_of_no_is_shown_as_ask() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.metadata_path(),
        r#"{"defaultUser":"","hosts":{"harbor":{"strictHostKeyPolicy":"no"}}}"#,
    )
    .expect("host metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor"]);
    click_named(pid, "button", "Select harbor");
    let shown = wait_until(Duration::from_secs(4), || {
        tree_contains(pid, "Host-key policy Ask")
    });
    assert!(
        shown,
        "a stored host-key policy of no is shown as ask, tree:\n{}",
        accessibility_tree(pid)
    );
}

#[test]
fn opening_the_host_list_does_not_record_last_use() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor"]);
    click_named(pid, "button", "Select harbor");
    thread::sleep(Duration::from_millis(400));

    let recorded = metadata_json(&app.home).and_then(|value| {
        value
            .get("hosts")
            .and_then(|hosts| hosts.get("harbor"))
            .and_then(|host| host.get("lastUsedAt"))
            .cloned()
    });
    assert!(
        recorded.is_none() || recorded == Some(serde_json::Value::Null),
        "opening the host list does not record last use, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    assert!(
        tree_contains(pid, "Last use Never"),
        "a host without a session still shows last use Never, tree:\n{}",
        accessibility_tree(pid)
    );
    assert!(
        !tree_contains(pid, "Quick connect"),
        "opening the host list does not offer quick connect, tree:\n{}",
        accessibility_tree(pid)
    );
}

#[test]
fn starting_a_saved_alias_session_records_last_use_and_leaves_the_ssh_config_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let config = "Host harbor\n  User deploy\nHost quay\n  User ops\n";
    home.write_ssh_config(config);
    let old_metadata = home.ssh_dir().join("nosuckshell.metadata.json");
    let old_contents = "{\"defaultUser\":\"legacy\",\"hosts\":{}}\n";
    fs::write(&old_metadata, old_contents).expect("old metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "quay"]);

    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    click_named(pid, "button", "Connect");

    let recorded = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| {
                value
                    .get("hosts")
                    .and_then(|hosts| hosts.get("harbor"))
                    .and_then(|host| host.get("lastUsedAt"))
                    .and_then(|last| last.as_u64())
            })
            .is_some_and(|last| last >= started.saturating_sub(2))
    });
    assert!(
        recorded,
        "starting a session to a saved alias records last use in NoSuckShell Next host metadata, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    let quay_last_use = metadata_json(&app.home).and_then(|value| {
        value
            .get("hosts")
            .and_then(|hosts| hosts.get("quay"))
            .and_then(|host| host.get("lastUsedAt"))
            .cloned()
    });
    assert!(
        quay_last_use.is_none() || quay_last_use == Some(serde_json::Value::Null),
        "starting a session records last use only for that saved alias, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("config")).unwrap(),
        config,
        "recording last use leaves the SSH config unchanged"
    );
    assert_eq!(
        fs::read_to_string(&old_metadata).unwrap(),
        old_contents,
        "recording last use leaves the old SSH-directory metadata file unchanged"
    );
}

#[test]
fn the_connected_filter_shows_the_host_with_a_running_session() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\nHost quay\n  User ops\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    wait_for_aliases(pid, &["harbor", "quay"]);

    click_named(pid, "button", "Connected");
    wait_for_aliases(pid, &[]);
    click_named(pid, "button", "Reset");
    wait_for_aliases(pid, &["harbor", "quay"]);

    click_named(pid, "button", "Connect");
    let started = wait_until(Duration::from_secs(6), || {
        metadata_json(&app.home)
            .and_then(|value| {
                value
                    .get("hosts")
                    .and_then(|hosts| hosts.get("harbor"))
                    .and_then(|host| host.get("lastUsedAt"))
                    .and_then(|last| last.as_u64())
            })
            .is_some()
    });
    assert!(
        started,
        "the saved-alias session starts before the Connected filter is applied, file: {:?}",
        fs::read_to_string(app.home.metadata_path()).ok()
    );

    click_named(pid, "button", "Connected");
    wait_for_aliases(pid, &["harbor"]);
    let aliases = listed_aliases(pid);
    assert!(
        !aliases.iter().any(|alias| alias == "quay"),
        "Connected hides a host that has no running session, got {aliases:?}"
    );
}

#[test]
fn stored_last_use_is_shown_and_the_last_use_filter_keeps_newest_first() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\nHost quay\n  User ops\nHost pier\n  User ops\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.metadata_path(),
        r#"{"defaultUser":"","hosts":{"harbor":{"lastUsedAt":100},"quay":{"lastUsedAt":200}}}"#,
    )
    .expect("host metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    assert!(
        wait_until(Duration::from_secs(6), || tree_contains(pid, "Last use 200")),
        "stored last use is shown, tree:\n{}",
        accessibility_tree(pid)
    );

    click_named(pid, "button", "Any last use");
    wait_for_aliases(pid, &["quay", "harbor"]);
}

#[test]
fn an_unreadable_metadata_or_views_file_shows_an_error_and_is_left_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    let damaged = "{not json";
    fs::write(home.metadata_path(), damaged).expect("damaged metadata");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let shown = wait_until(Duration::from_secs(6), || {
        tree_contains(pid, "The host metadata could not be read.")
    });
    assert!(
        shown,
        "unreadable host metadata shows an error, tree:\n{}",
        accessibility_tree(pid)
    );
    click_favorite(pid, "harbor");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        fs::read_to_string(app.home.metadata_path()).unwrap(),
        damaged,
        "unreadable host metadata is not overwritten"
    );
}

#[test]
fn an_unreadable_views_file_shows_an_error_and_is_left_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    let damaged = "{not json";
    fs::write(home.views_path(), damaged).expect("damaged views");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let shown = wait_until(Duration::from_secs(6), || {
        tree_contains(pid, "The host-list views could not be read.")
    });
    assert!(
        shown,
        "unreadable host-list views show an error, tree:\n{}",
        accessibility_tree(pid)
    );
    click_named(pid, "button", "New view");
    type_into(pid, "View name", "Should not save");
    click_named(pid, "button", "Save view");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        fs::read_to_string(app.home.views_path()).unwrap(),
        damaged,
        "unreadable host-list views are not overwritten"
    );
}

#[test]
fn a_saved_view_keeps_a_nested_filter_and_an_empty_filter_still_uses_the_temporary_filters() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\nHost quay\n  User ops\nHost pier\n  User ops\n");
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.views_path(),
        r#"[
          {
            "id": "nested",
            "name": "Ops nested",
            "order": 0,
            "filterGroup": {
              "id": "root",
              "mode": "and",
              "rules": [],
              "groups": [
                {
                  "id": "child",
                  "mode": "or",
                  "rules": [
                    {"id": "a", "field": "user", "operator": "equals", "value": "ops"}
                  ],
                  "groups": []
                }
              ]
            },
            "sortRules": [],
            "createdAt": 1,
            "updatedAt": 1
          },
          {
            "id": "open",
            "name": "Open view",
            "order": 1,
            "filterGroup": {"id": "open", "mode": "and", "rules": [], "groups": []},
            "sortRules": [{"field": "host", "direction": "desc"}],
            "createdAt": 1,
            "updatedAt": 1
          }
        ]"#,
    )
    .expect("saved views");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    click_named(pid, "button", "Ops nested");
    wait_for_aliases(pid, &["pier", "quay"]);

    click_named(pid, "button", "Open view");
    wait_for_aliases(pid, &["quay", "pier", "harbor"]);
    type_into(pid, "Search hosts", "harbor");
    wait_for_aliases(pid, &["harbor"]);
}
