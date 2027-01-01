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

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-edit-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-edit-{pid}-padded.png"));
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

    fn ssh_dir(&self) -> PathBuf {
        self.path().join(".ssh")
    }

    fn write_ssh_config(&self, contents: &str) {
        fs::write(self.ssh_dir().join("config"), contents).expect("ssh config");
    }

    fn read_ssh_config(&self) -> String {
        fs::read_to_string(self.ssh_dir().join("config")).expect("read ssh config")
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

fn click_host_action(pid: u32, alias: &str, action: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
alias = sys.argv[2]
action = sys.argv[3]
Atspi.init()

def find_app():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None:
            continue
        try:
            if app.get_process_id() == pid:
                return app
        except Exception:
            continue
    return None

def walk(node, visit):
    if node is None:
        return None
    try:
        found = visit(node)
        if found is not None:
            return found
        for index in range(node.get_child_count()):
            found = walk(node.get_child_at_index(index), visit)
            if found is not None:
                return found
    except Exception:
        return None
    return None

app = find_app()
if app is None:
    raise SystemExit("app not found")

def find_item(node):
    try:
        if (node.get_role_name() or "") == "list item" and (node.get_name() or "") == alias:
            return node
    except Exception:
        return None
    return None

item = walk(app, find_item)
if item is None:
    raise SystemExit(f"host {alias} not found")

def find_button(node):
    try:
        if (node.get_role_name() or "") == "button" and (node.get_name() or "") == action:
            return node
    except Exception:
        return None
    return None

button = walk(item, find_button)
if button is None:
    raise SystemExit(f"{action} for {alias} not found")
iface = button.get_action_iface()
if iface is None or not iface.do_action(0):
    raise SystemExit(f"could not {action} {alias}")
print("clicked")
"#;
    let clicked = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", script, &pid.to_string(), alias, action])
            .output()
            .expect("click host action");
        output.status.success()
    });
    assert!(clicked, "{action} {alias}");
}

fn click_named_button(pid: u32, name: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
name = sys.argv[2]
Atspi.init()

def find_app():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None:
            continue
        try:
            if app.get_process_id() == pid:
                return app
        except Exception:
            continue
    return None

def walk(node):
    if node is None:
        return None
    try:
        if (node.get_role_name() or "") == "button" and (node.get_name() or "") == name:
            return node
        for index in range(node.get_child_count()):
            found = walk(node.get_child_at_index(index))
            if found is not None:
                return found
    except Exception:
        return None
    return None

app = find_app()
if app is None:
    raise SystemExit("app not found")
button = walk(app)
if button is None:
    raise SystemExit(f"button {name} not found")
iface = button.get_action_iface()
if iface is None or not iface.do_action(0):
    raise SystemExit(f"could not click {name}")
print("clicked")
"#;
    let clicked = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", script, &pid.to_string(), name])
            .output()
            .expect("click button");
        output.status.success()
    });
    assert!(clicked, "click {name}");
}

fn fill_raw_editor(pid: u32, value: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def find_app():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None:
            continue
        try:
            if app.get_process_id() == pid:
                return app
        except Exception:
            continue
    return None

SIDE_PANEL_ENTRIES = {
    "Search hosts",
    "Port filter",
    "Tag filter",
    "Default user",
    "Host tags",
    "View name",
    "Filter value",
}

def walk(node):
    if node is None:
        return None
    try:
        role = (node.get_role_name() or "").lower()
        name = node.get_name() or ""
        if "multiline" in role or role in ("text", "entry"):
            if name not in SIDE_PANEL_ENTRIES:
                return node
        for index in range(node.get_child_count()):
            found = walk(node.get_child_at_index(index))
            if found is not None:
                return found
    except Exception:
        return None
    return None

app = find_app()
if app is None:
    raise SystemExit("app not found")
target = walk(app)
if target is None:
    raise SystemExit("raw editor not found")
component = target.get_component_iface()
if component is not None:
    component.grab_focus()
print(target.get_role_name(), target.get_name())
"#;
    focus_window(pid);
    let focused = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", script, &pid.to_string()])
            .output()
            .expect("focus raw editor");
        output.status.success()
    });
    assert!(focused, "focus the raw SSH config editor");
    let select = Command::new("wtype")
        .args(["-M", "ctrl", "-k", "a", "-m", "ctrl"])
        .status()
        .expect("select raw editor text");
    assert!(select.success(), "select raw editor text");
    let clear = Command::new("wtype")
        .args(["-k", "BackSpace"])
        .status()
        .expect("clear raw editor");
    assert!(clear.success(), "clear raw editor");
    if !value.is_empty() {
        for (index, line) in value.split('\n').enumerate() {
            if index > 0 {
                let enter = Command::new("wtype")
                    .args(["-k", "Return"])
                    .status()
                    .expect("type raw editor newline");
                assert!(enter.success(), "type raw editor newline");
            }
            if !line.is_empty() {
                let typed = Command::new("wtype")
                    .arg(line)
                    .status()
                    .expect("type raw editor value");
                assert!(typed.success(), "type raw editor value");
            }
        }
    }
    thread::sleep(Duration::from_millis(200));
}

fn fill_named_field(pid: u32, placeholder_or_value: &str, value: &str) {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
needle = sys.argv[2]
Atspi.init()

def find_app():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None:
            continue
        try:
            if app.get_process_id() == pid:
                return app
        except Exception:
            continue
    return None

matches = []

def walk(node):
    if node is None:
        return
    try:
        role = node.get_role_name() or ""
        name = node.get_name() or ""
        if role in ("text", "entry", "editbar") or "text" in role:
            matches.append((role, name, node))
        for index in range(node.get_child_count()):
            walk(node.get_child_at_index(index))
    except Exception:
        return

app = find_app()
if app is None:
    raise SystemExit("app not found")
walk(app)
for role, name, node in matches:
    print(f"{role}:{name}")
target = None
for role, name, node in matches:
    if name == needle:
        target = node
        break
if target is None:
    raise SystemExit("field not found")
component = target.get_component_iface()
if component is not None:
    component.grab_focus()
print("focused")
"#;
    focus_window(pid);
    let focused = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", script, &pid.to_string(), placeholder_or_value])
            .output()
            .expect("focus field");
        if !output.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&output.stdout));
            eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        }
        output.status.success()
    });
    assert!(focused, "focus field {placeholder_or_value}");
    let select = Command::new("wtype")
        .args(["-M", "ctrl", "-k", "a", "-m", "ctrl"])
        .status()
        .expect("select field text");
    assert!(select.success(), "select field text");
    if value.is_empty() {
        let clear = Command::new("wtype")
            .args(["-k", "BackSpace"])
            .status()
            .expect("clear field");
        assert!(clear.success(), "clear field");
    } else {
        let typed = Command::new("wtype")
            .arg(value)
            .status()
            .expect("type field value");
        assert!(typed.success(), "type field value");
    }
    thread::sleep(Duration::from_millis(150));
}

fn copied_config_matches(ssh_dir: &Path, original: &str) -> bool {
    let Ok(entries) = fs::read_dir(ssh_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("config.bak.")
            && fs::read_to_string(entry.path()).ok().as_deref() == Some(original)
    })
}

#[test]
fn editing_one_host_changes_only_that_host_block() {
    let _accessibility = AccessibilitySession::enable();
    let original = "\
# keep this comment
Include extra.conf

Host *
  ServerAliveInterval 30

Match host other
  User nobody

Host harbor
  # inside harbor
  HostName old.example
  User deploy
  ForwardAgent yes

Host quay
  User other
";
    let include = "Host includedbox\n  User inc\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    fs::write(home.ssh_dir().join("extra.conf"), include).expect("include file");

    let app = start_app(home);
    let pid = app.child.id();
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("harbor")
    });
    assert!(listed, "harbor is listed before editing, got: {text}");

    click_host_action(pid, "harbor", "Edit");
    let opened = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("savehost") || text.contains("edithost")
    });
    assert!(opened, "editing harbor opens the host form, got: {text}");

    fill_named_field(pid, "deploy", "ops");
    click_named_button(pid, "Save host");

    let saved = wait_until(Duration::from_secs(6), || {
        app.home.read_ssh_config().contains("User ops")
    });
    let written = app.home.read_ssh_config();
    assert!(saved, "saving harbor writes the new user, got:\n{written}");
    assert!(
        written.contains("# keep this comment")
            && written.contains("Include extra.conf")
            && written.contains("Host *")
            && written.contains("ServerAliveInterval 30")
            && written.contains("Match host other")
            && written.contains("User nobody")
            && written.contains("# inside harbor")
            && written.contains("HostName old.example")
            && written.contains("ForwardAgent yes")
            && written.contains("Host quay")
            && written.contains("User other"),
        "editing harbor leaves comments, Include, Match, Host *, and unknown directives, got:\n{written}"
    );
    assert!(
        !written.contains("User deploy"),
        "the edited host block no longer has the old user, got:\n{written}"
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("extra.conf")).unwrap(),
        include,
        "editing a host in the main config does not rewrite an Include file"
    );
    assert!(
        copied_config_matches(&app.home.ssh_dir(), original),
        "the affected file is copied before the write"
    );
}

#[test]
fn clearing_a_written_field_removes_that_line_from_the_host_block() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName old.example\n  User deploy\n  Port 2222\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    let listed = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("harbor")
    });
    assert!(listed, "harbor is listed before clearing a field");

    click_host_action(pid, "harbor", "Edit");
    let opened = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("savehost")
    });
    assert!(opened, "editing harbor opens the host form");

    fill_named_field(pid, "deploy", "");
    click_named_button(pid, "Save host");

    let saved = wait_until(Duration::from_secs(6), || {
        !app.home.read_ssh_config().contains("User deploy")
    });
    let written = app.home.read_ssh_config();
    assert!(
        saved,
        "clearing User removes the User line, got:\n{written}"
    );
    assert!(
        written.contains("HostName old.example") && written.contains("Port 2222"),
        "clearing User leaves the other written fields, got:\n{written}"
    );
    assert!(
        !written.to_lowercase().contains("\n  user ")
            && !written.to_lowercase().contains("\nuser "),
        "an empty User field removes the matching line, got:\n{written}"
    );
}

#[test]
fn deleting_one_alias_from_a_multi_alias_host_line_leaves_the_other_aliases() {
    let _accessibility = AccessibilitySession::enable();
    let original =
        "Host prod staging\n  User deploy\n  HostName shared.example\n\nHost other\n  User other\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    let listed = wait_until(Duration::from_secs(6), || {
        let text = visible_text(pid);
        text.contains("prod") && text.contains("staging")
    });
    assert!(
        listed,
        "both aliases on the multi-alias Host line are listed"
    );

    click_host_action(pid, "prod", "Delete");

    let saved = wait_until(Duration::from_secs(6), || {
        let written = app.home.read_ssh_config();
        written.contains("Host staging") && !written.contains("prod")
    });
    let written = app.home.read_ssh_config();
    assert!(
        saved,
        "deleting prod leaves staging on the Host line, got:\n{written}"
    );
    assert!(
        written.contains("User deploy")
            && written.contains("HostName shared.example")
            && written.contains("Host other"),
        "deleting one alias leaves the shared host block and the other hosts, got:\n{written}"
    );
}

#[test]
fn deleting_a_host_removes_its_block_and_immediately_preceding_comments() {
    let _accessibility = AccessibilitySession::enable();
    let original = "\
Host keep
  User keep

# belongs to drop
# still drop
Host drop
  User drop

# belongs to after
Host after
  User after
";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    let listed = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("drop")
    });
    assert!(listed, "drop is listed before delete");

    click_host_action(pid, "drop", "Delete");

    let saved = wait_until(Duration::from_secs(6), || {
        !app.home.read_ssh_config().contains("Host drop")
    });
    let written = app.home.read_ssh_config();
    assert!(
        saved,
        "deleting drop removes that host block, got:\n{written}"
    );
    assert!(
        !written.contains("# belongs to drop") && !written.contains("# still drop"),
        "delete removes immediately preceding comments, got:\n{written}"
    );
    assert!(
        written.contains("Host keep")
            && written.contains("# belongs to after")
            && written.contains("Host after"),
        "delete leaves other hosts and the next host's preceding comments, got:\n{written}"
    );
}

#[test]
fn a_new_host_block_is_appended_to_the_main_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    click_named_button(pid, "Add host");
    let opened = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("savehost")
    });
    assert!(opened, "Add host opens the host form");

    fill_named_field(pid, "Host alias", "newbox");
    fill_named_field(pid, "HostName", "new.example");
    fill_named_field(pid, "User", "ops");
    click_named_button(pid, "Save host");

    let saved = wait_until(Duration::from_secs(6), || {
        app.home.read_ssh_config().contains("Host newbox")
    });
    let written = app.home.read_ssh_config();
    assert!(
        saved,
        "a new host is written to the SSH config, got:\n{written}"
    );
    assert!(
        written.starts_with(original) || written.contains("Host harbor\n  User deploy"),
        "the existing main config stays in place, got:\n{written}"
    );
    let harbor_at = written.find("Host harbor").expect("harbor remains");
    let new_at = written.find("Host newbox").expect("new host appended");
    assert!(
        new_at > harbor_at,
        "a new host block is appended to the main config, got:\n{written}"
    );
    assert!(
        written.contains("HostName new.example") && written.contains("User ops"),
        "the new host block contains the written fields, got:\n{written}"
    );
}

#[test]
fn editing_a_host_in_an_include_file_writes_only_that_file_and_copies_it_first() {
    let _accessibility = AccessibilitySession::enable();
    let main = "Include extra.conf\n\nHost harbor\n  User deploy\n";
    let include = "Host includedbox\n  User inc\n  ForwardAgent yes\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(main);
    fs::write(home.ssh_dir().join("extra.conf"), include).expect("include file");

    let app = start_app(home);
    let pid = app.child.id();
    let listed = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("includedbox")
    });
    assert!(listed, "the included host is listed");

    click_host_action(pid, "includedbox", "Edit");
    let opened = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("savehost")
    });
    assert!(opened, "editing the included host opens the host form");

    fill_named_field(pid, "inc", "remote");
    click_named_button(pid, "Save host");

    let saved = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(app.home.ssh_dir().join("extra.conf"))
            .unwrap()
            .contains("User remote")
    });
    let written_include = fs::read_to_string(app.home.ssh_dir().join("extra.conf")).unwrap();
    assert!(
        saved,
        "saving the included host writes the Include file, got:\n{written_include}"
    );
    assert!(
        written_include.contains("ForwardAgent yes"),
        "unknown directives in the included host block stay, got:\n{written_include}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        main,
        "a write in an Include file does not rewrite the main config"
    );
    let copied = fs::read_dir(app.home.ssh_dir())
        .unwrap()
        .flatten()
        .any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("extra.conf.bak.")
                && fs::read_to_string(entry.path()).ok().as_deref() == Some(include)
        });
    assert!(
        copied,
        "the affected Include file is copied before the write"
    );
}

#[test]
fn the_raw_editor_saves_the_ssh_config_exactly_as_written() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let rewritten = "# typed by hand\nHost *\n  ServerAliveInterval 15\n\nHost harbor\n  User deploy\n  ForwardAgent yes\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    click_named_button(pid, "Edit SSH config");
    let opened = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("savesshconfig")
    });
    assert!(opened, "the raw editor opens");

    fill_raw_editor(pid, rewritten);
    click_named_button(pid, "Save SSH config");

    let saved = wait_until(Duration::from_secs(6), || {
        app.home.read_ssh_config() == rewritten
    });
    let written = app.home.read_ssh_config();
    assert!(
        saved,
        "the raw editor saves the SSH config exactly as written, got:\n{written}"
    );
    assert!(
        copied_config_matches(&app.home.ssh_dir(), original),
        "the affected file is copied before the raw editor write"
    );
}

#[test]
fn host_edit_controls_are_reachable_by_a_screen_reader() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let listed = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("harbor")
    });
    assert!(listed, "harbor is listed before checking accessibility");

    let tree_script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def walk(node, depth, out):
    if node is None or depth > 24:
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
    let mut tree = String::new();
    let listed_controls = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", tree_script, &pid.to_string()])
            .output()
            .expect("read accessibility tree");
        tree = String::from_utf8_lossy(&output.stdout).into_owned();
        let lower = tree.to_lowercase();
        lower.contains("add host")
            && lower.contains("edit ssh config")
            && lower.contains("button:edit")
    });
    assert!(
        listed_controls,
        "add, edit, and raw editor controls are reachable by a screen reader, got: {tree}"
    );

    click_host_action(pid, "harbor", "Edit");
    let form_reachable = wait_until(Duration::from_secs(8), || {
        let output = Command::new("python3")
            .args(["-c", tree_script, &pid.to_string()])
            .output()
            .expect("read accessibility tree");
        tree = String::from_utf8_lossy(&output.stdout).into_owned();
        let lower = tree.to_lowercase();
        lower.contains("save host")
            && lower.contains("hostname")
            && lower.contains("user")
            && lower.contains("deploy")
    });
    assert!(
        form_reachable,
        "host form fields and Save host are reachable by a screen reader, got: {tree}"
    );
}
