use std::fs;
use std::os::unix::fs::PermissionsExt;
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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-identity-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-identity-{pid}-padded.png"));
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

    fn next_dir(&self) -> PathBuf {
        self.data_home().join("NoSuckShell Next")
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
    start_app_with(home, None, None)
}

fn start_app_with(home: IsolatedHome, path: Option<&str>, master_key: Option<&str>) -> RunningApp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"));
    command
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env_remove("NOSUCKSHELL_MASTER_KEY")
        .env_remove("SSH_AUTH_SOCK")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    if let Some(master_key) = master_key {
        command.env("NOSUCKSHELL_MASTER_KEY", master_key);
    }
    let child = command.spawn().expect("start nosuckshell-next");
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

fn accessibility_tree(pid: u32) -> String {
    let script = r#"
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
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("read the accessibility tree");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn fill_named_field(pid: u32, field_name: &str, value: &str) {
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
            .args(["-c", script, &pid.to_string(), field_name])
            .output()
            .expect("focus field");
        output.status.success()
    });
    assert!(focused, "focus field {field_name}");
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

#[test]
fn a_user_can_be_created_in_the_identity_store_without_writing_the_ssh_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    wait_for_control(pid, "Identity Store");

    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add user");

    click_named_button(pid, "Add user");
    fill_named_field(pid, "Display name", "Ops lead");
    fill_named_field(pid, "SSH user", "ops");
    click_named_button(pid, "Save user");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mut store = String::new();
    let mut tree = String::new();
    let saved = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        tree = accessibility_tree(pid);
        store.contains("Ops lead") && tree.contains("Ops lead")
    });
    let text = visible_text(pid);
    assert!(
        saved,
        "the created user is shown, store: {store}, tree: {tree}, text: {text}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving a user does not write the SSH config"
    );
    let store = fs::read_to_string(app.home.next_dir().join("nosuckshell.store.v1.json"))
        .expect("Identity Store file");
    assert!(
        store.contains("Ops lead") && store.contains("ops"),
        "the Identity Store file keeps the created user, got: {store}"
    );
    assert!(
        !app.home.read_ssh_config().contains("Host ops"),
        "saving a user does not create a host"
    );
}

fn write_ssh_standin(dir: &Path, body: &str) -> String {
    fs::create_dir_all(dir).expect("stand-in directory");
    let ssh = dir.join("ssh");
    fs::write(&ssh, body).expect("ssh stand-in");
    let mut permissions = fs::metadata(&ssh).expect("stand-in metadata").permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&ssh, permissions).expect("stand-in mode");
    format!("{}:/usr/bin:/bin", dir.display())
}

fn recording_ssh(dir: &Path, log: &Path) -> String {
    write_ssh_standin(
        dir,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
            log.display()
        ),
    )
}

fn start_saved_host(pid: u32, alias: &str) {
    focus_window(pid);
    let started = wait_until(Duration::from_secs(8), || {
        activate_host_action(pid, alias, "Connect")
    });
    assert!(started, "start the saved host {alias}");
}

fn activate_host_action(pid: u32, alias: &str, action_name: &str) -> bool {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
alias = sys.argv[2]
wanted = sys.argv[3]
Atspi.init()

def click(node):
    try:
        action = node.get_action_iface()
        if action is not None and action.get_n_actions() > 0:
            action.do_action(0)
            return True
    except Exception:
        return False
    return False

def find_action(node, depth):
    if node is None or depth > 24:
        return False
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return False
    if name == wanted and role == "button" and click(node):
        return True
    try:
        count = node.get_child_count()
    except Exception:
        return False
    for index in range(count):
        try:
            if find_action(node.get_child_at_index(index), depth + 1):
                return True
        except Exception:
            continue
    return False

def walk(node, depth):
    if node is None or depth > 24:
        return False
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return False
    if alias and role == "list item" and name.startswith(alias):
        return find_action(node, 0)
    try:
        count = node.get_child_count()
    except Exception:
        return False
    for index in range(count):
        try:
            if walk(node.get_child_at_index(index), depth + 1):
                return True
        except Exception:
            continue
    return False

desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is None:
        continue
    try:
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid and walk(app, 0):
        print("ACTIVATED")
        sys.exit(0)
print("MISSING")
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), alias, action_name])
        .output()
        .expect("activate control");
    String::from_utf8_lossy(&output.stdout).contains("ACTIVATED")
}

fn write_store(home: &IsolatedHome, store: &str) {
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(home.next_dir().join("nosuckshell.store.v1.json"), store).expect("identity store");
}

fn wait_for_text(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains(needle)
    });
    assert!(seen, "window shows {needle}, got: {text}");
    text
}

#[test]
fn a_host_binding_overrides_a_saved_alias_without_writing_the_ssh_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {
    "ops-lead": {
      "id": "ops-lead",
      "name": "Ops lead",
      "username": "ops",
      "hostName": "other.example",
      "proxyJump": "jumpbox",
      "keyRefs": [],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "groups": {},
  "keys": {},
  "tags": {},
  "hostBindings": {
    "harbor": {
      "userId": "ops-lead",
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }
  }
}"#,
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.split_whitespace().any(|arg| arg == "harbor"),
        "the session still uses the host alias, got: {argv}"
    );
    assert!(
        argv.contains("User=ops") || argv.contains("ops@"),
        "the linked user overrides the SSH user, got: {argv}"
    );
    assert!(
        argv.contains("HostName=other.example"),
        "the linked user overrides HostName, got: {argv}"
    );
    assert!(
        argv.contains("jumpbox"),
        "the linked user overrides ProxyJump, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "a host binding override does not write the SSH config"
    );
}

#[test]
fn a_path_key_stores_only_the_path() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let key_path = home.path().join("ops-path-key");
    fs::write(&key_path, "path-key-material-must-not-be-copied\n").expect("path key file");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    let mut tree = String::new();
    let opened = wait_until(Duration::from_secs(6), || {
        tree = accessibility_tree(pid);
        tree.contains("Add path key")
    });
    assert!(opened, "the Identity Store offers a path key, tree: {tree}");
    click_named_button(pid, "Add path key");
    fill_named_field(pid, "Key name", "Ops path");
    fill_named_field(pid, "Identity file path", key_path.to_str().unwrap());
    click_named_button(pid, "Save path key");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mut store = String::new();
    let mut tree = String::new();
    let saved = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        tree = accessibility_tree(pid);
        store.contains("Ops path") && tree.contains("Ops path")
    });
    let text = visible_text(pid);
    assert!(
        saved,
        "the created path key is shown, store: {store}, tree: {tree}, text: {text}"
    );
    assert!(
        store.contains(key_path.to_str().unwrap()),
        "a path key stores the path, got: {store}"
    );
    assert!(
        !store.contains("path-key-material-must-not-be-copied"),
        "a path key does not copy the private key into the store, got: {store}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving a path key does not write the SSH config"
    );
}

fn test_secret() -> String {
    let mut bytes = [0_u8; 12];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .expect("test secret");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn generate_private_key(path: &Path) -> String {
    let status = Command::new("ssh-keygen")
        .args([
            "-t",
            "ed25519",
            "-N",
            "",
            "-f",
            path.to_str().unwrap(),
            "-q",
        ])
        .status()
        .expect("generate a test key");
    assert!(status.success(), "generate a test key");
    fs::read_to_string(path).expect("read the test key")
}

fn paste_named_field(pid: u32, field_name: &str, value: &str) {
    let copied = Command::new("wl-copy")
        .arg("--")
        .arg(value)
        .status()
        .expect("copy field value");
    assert!(copied.success(), "copy field value");
    focus_named_field(pid, field_name);
    let pasted = Command::new("wtype")
        .args(["-M", "ctrl", "-k", "v", "-m", "ctrl"])
        .status()
        .expect("paste field value");
    assert!(pasted.success(), "paste field value");
    thread::sleep(Duration::from_millis(150));
}

fn focus_named_field(pid: u32, field_name: &str) {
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
        if role in ("text", "entry", "editbar", "password text") or "text" in role:
            matches.append((role, name, node))
        for index in range(node.get_child_count()):
            walk(node.get_child_at_index(index))
    except Exception:
        return

app = find_app()
if app is None:
    raise SystemExit("app not found")
walk(app)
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
            .args(["-c", script, &pid.to_string(), field_name])
            .output()
            .expect("focus field");
        output.status.success()
    });
    assert!(focused, "focus field {field_name}");
}

fn wait_for_control(pid: u32, name: &str) {
    let mut tree = String::new();
    let seen = wait_until(Duration::from_secs(6), || {
        tree = accessibility_tree(pid);
        tree.contains(name)
    });
    assert!(seen, "window offers {name}, tree: {tree}");
}

#[test]
fn an_encrypted_key_is_created_from_pasted_private_key_material() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let passphrase = test_secret();

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Save encrypted key");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mut store = String::new();
    let mut tree = String::new();
    let saved = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        tree = accessibility_tree(pid);
        store.contains("Ops encrypted") && tree.contains("Ops encrypted")
    });
    let text = visible_text(pid);
    assert!(
        saved,
        "the created encrypted key is shown, store: {store}, tree: {tree}, text: {text}"
    );
    assert!(
        store.contains("ciphertext"),
        "an encrypted key keeps encrypted material, got: {store}"
    );
    assert!(
        !store.contains("BEGIN OPENSSH PRIVATE KEY") && !store.contains(&private_key),
        "an encrypted key does not keep the private key in the clear"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving an encrypted key does not write the SSH config"
    );
}

#[test]
fn a_locked_encrypted_key_prevents_a_session_that_has_no_other_identity() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let passphrase = test_secret();
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Ops encrypted");

    wait_for_control(pid, "Add host binding");
    click_named_button(pid, "Add host binding");
    fill_named_field(pid, "Host alias", "harbor");
    fill_named_field(pid, "Primary key", "Ops encrypted");
    click_named_button(pid, "Save host binding");
    wait_for_control(pid, "harbor");
    click_named_button(pid, "Close");
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");

    let text = wait_for_text(pid, "mustbeunlocked");
    assert!(
        text.contains("mustbeunlocked"),
        "a locked key says it must be unlocked, got: {text}"
    );
    let later = visible_text(pid);
    assert!(
        !later.contains("remoteopen"),
        "a locked key does not start the session, got: {later}"
    );
    assert!(!log.is_file(), "a locked key does not start ssh");
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving a host binding does not write the SSH config"
    );
}

fn runtime_key_files(next_dir: &Path) -> Vec<PathBuf> {
    let dir = next_dir.join("runtime").join("keys");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect()
}

#[test]
fn unlocking_a_key_lets_the_session_use_it_and_locking_it_again_removes_the_runtime_file() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let passphrase = test_secret();
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Ops encrypted");
    wait_for_control(pid, "Add host binding");
    click_named_button(pid, "Add host binding");
    fill_named_field(pid, "Host alias", "harbor");
    fill_named_field(pid, "Primary key", "Ops encrypted");
    click_named_button(pid, "Save host binding");
    wait_for_control(pid, "Unlock");
    click_named_button(pid, "Unlock");
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Unlock key");

    let mut runtime = Vec::new();
    let unlocked = wait_until(Duration::from_secs(6), || {
        runtime = runtime_key_files(&app.home.next_dir());
        runtime.len() == 1
    });
    assert!(unlocked, "unlocking a key writes a runtime file");
    let runtime_path = runtime[0].clone();
    let mode = fs::metadata(&runtime_path)
        .expect("runtime key metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "the runtime key is readable only by the user");
    assert!(
        runtime_path.starts_with(app.home.next_dir()),
        "the runtime key stays in the NoSuckShell Next directory"
    );

    click_named_button(pid, "Close");
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains(runtime_path.to_str().unwrap()),
        "the unlocked key is passed to ssh, got: {argv}"
    );
    assert!(
        argv.contains("IdentitiesOnly=yes"),
        "a store key is used with IdentitiesOnly, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "using an unlocked key does not write the SSH config"
    );

    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Lock");
    click_named_button(pid, "Lock");
    let locked = wait_until(Duration::from_secs(6), || {
        runtime_key_files(&app.home.next_dir()).is_empty() && !runtime_path.exists()
    });
    assert!(locked, "locking a key removes the runtime file");
}

#[test]
fn deleting_a_binding_leaves_the_host_in_the_ssh_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {},
  "groups": {},
  "keys": {},
  "tags": {},
  "hostBindings": {
    "harbor": {
      "userId": null,
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [],
      "proxyJump": "jumpbox",
      "legacyProxyCommand": ""
    }
  }
}"#,
    );

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Delete binding");
    click_named_button(pid, "Delete binding");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mut store = String::new();
    let gone = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        !store.contains("jumpbox")
    });
    assert!(
        gone,
        "the deleted binding is removed from the Identity Store, got: {store}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "deleting a binding leaves the host in the SSH config"
    );
    click_named_button(pid, "Close");
    wait_for_text(pid, "harbor");
    let tree = accessibility_tree(pid);
    assert!(
        tree.contains("harbor"),
        "deleting a binding leaves the host in the host list, tree: {tree}"
    );
}

#[test]
fn a_store_proxy_jump_wins_over_a_store_proxy_command() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {},
  "groups": {},
  "keys": {},
  "tags": {},
  "hostBindings": {
    "harbor": {
      "userId": null,
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [],
      "proxyJump": "jumpbox",
      "legacyProxyCommand": "ssh -W %h:%p proxy"
    }
  }
}"#,
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains("ProxyJump=jumpbox"),
        "a store ProxyJump is passed to ssh, got: {argv}"
    );
    assert!(
        !argv.contains("ProxyCommand="),
        "a store ProxyJump wins over a store ProxyCommand, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "a store jump override does not write the SSH config"
    );
}

#[test]
fn groups_do_not_change_the_connection_of_a_session() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {
    "ops-lead": {
      "id": "ops-lead",
      "name": "Ops lead",
      "username": "ops",
      "hostName": "other.example",
      "proxyJump": "userjump",
      "keyRefs": [],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "groups": {
    "admins": {
      "id": "admins",
      "name": "Admins",
      "memberUserIds": ["ops-lead"],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "keys": {},
  "tags": {},
  "hostBindings": {
    "harbor": {
      "userId": null,
      "groupIds": ["admins"],
      "tagIds": [],
      "keyRefs": [],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }
  }
}"#,
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        !argv.contains("User=ops")
            && !argv.contains("HostName=other.example")
            && !argv.contains("userjump"),
        "groups do not change the connection of a session, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "a group assignment does not write the SSH config"
    );
}

#[test]
fn a_session_uses_the_primary_key_of_the_binding() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let spare = home.path().join("spare-key");
    let primary = home.path().join("primary-key");
    fs::write(&spare, "spare\n").expect("spare key");
    fs::write(&primary, "primary\n").expect("primary key");
    write_store(
        &home,
        &format!(
            r#"{{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {{}},
  "groups": {{}},
  "keys": {{
    "spare": {{
      "type": "path",
      "id": "spare",
      "name": "Spare",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }},
    "main": {{
      "type": "path",
      "id": "main",
      "name": "Main",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }}
  }},
  "tags": {{}},
  "hostBindings": {{
    "harbor": {{
      "userId": null,
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [
        {{ "keyId": "spare", "usage": "secondary" }},
        {{ "keyId": "main", "usage": "primary" }}
      ],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }}
  }}
}}"#,
            spare.display(),
            primary.display()
        ),
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains(primary.to_str().unwrap()),
        "the session uses the primary key of the binding, got: {argv}"
    );
    assert!(
        !argv.contains(spare.to_str().unwrap()),
        "the other linked keys are not also passed, got: {argv}"
    );
    assert!(
        argv.contains("IdentitiesOnly=yes"),
        "a store key is used with IdentitiesOnly, got: {argv}"
    );
}

#[test]
fn store_objects_can_be_edited_and_deleted() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {
    "ops-lead": {
      "id": "ops-lead",
      "name": "Ops lead",
      "username": "ops",
      "hostName": "",
      "proxyJump": "",
      "keyRefs": [],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "groups": {
    "admins": {
      "id": "admins",
      "name": "Admins",
      "memberUserIds": ["ops-lead"],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "keys": {
    "spare": {
      "type": "path",
      "id": "spare",
      "name": "Spare",
      "identityFilePath": "/var/tmp/spare-key",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "tags": {
    "prod": {
      "id": "prod",
      "name": "prod",
      "createdAt": 1,
      "updatedAt": 1
    }
  },
  "hostBindings": {
    "harbor": {
      "userId": "ops-lead",
      "groupIds": ["admins"],
      "tagIds": ["prod"],
      "keyRefs": [{ "keyId": "spare", "usage": "primary" }],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }
  }
}"#,
    );

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Edit Ops lead");
    click_named_button(pid, "Edit Ops lead");
    fill_named_field(pid, "Ops lead", "Ops chief");
    click_named_button(pid, "Save user");
    wait_for_control(pid, "Ops chief");

    wait_for_control(pid, "Add group");
    click_named_button(pid, "Add group");
    fill_named_field(pid, "Group name", "Builders");
    click_named_button(pid, "Save group");
    wait_for_control(pid, "Builders");
    click_named_button(pid, "Edit Builders");
    fill_named_field(pid, "Builders", "Crew");
    click_named_button(pid, "Save group");
    wait_for_control(pid, "Crew");

    wait_for_control(pid, "Add tag");
    click_named_button(pid, "Add tag");
    fill_named_field(pid, "Tag name", "lab");
    click_named_button(pid, "Save tag");
    wait_for_control(pid, "lab");
    click_named_button(pid, "Edit lab");
    fill_named_field(pid, "lab", "staging");
    click_named_button(pid, "Save tag");
    wait_for_control(pid, "staging");

    click_named_button(pid, "Edit Spare");
    fill_named_field(pid, "Spare", "Backup");
    click_named_button(pid, "Save key");
    wait_for_control(pid, "Backup");

    click_named_button(pid, "Edit harbor");
    fill_named_field(pid, "ProxyJump", "jumpbox");
    click_named_button(pid, "Save host binding");
    wait_for_control(pid, "harbor");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mut store = String::new();
    let edited = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        store.contains("Ops chief")
            && store.contains("Crew")
            && store.contains("staging")
            && store.contains("Backup")
            && store.contains("jumpbox")
    });
    assert!(edited, "edited store objects are kept, got: {store}");

    click_named_button(pid, "Delete Ops chief");
    click_named_button(pid, "Delete Crew");
    click_named_button(pid, "Delete staging");
    click_named_button(pid, "Delete Backup");
    let deleted = wait_until(Duration::from_secs(6), || {
        store = fs::read_to_string(&store_path).unwrap_or_default();
        !store.contains("Ops chief")
            && !store.contains("Crew")
            && !store.contains("staging")
            && !store.contains("Backup")
    });
    assert!(deleted, "deleted store objects are removed, got: {store}");
    assert!(
        !store.contains("ops-lead") && !store.contains("\"spare\""),
        "deleting a store object removes its references, got: {store}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "editing and deleting store objects does not write the SSH config"
    );
}

#[test]
fn an_encrypted_key_unlocks_with_the_master_key_when_no_passphrase_is_entered() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let master_key = test_secret();
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), Some(&master_key));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Ops encrypted");
    wait_for_control(pid, "Add host binding");
    click_named_button(pid, "Add host binding");
    fill_named_field(pid, "Host alias", "harbor");
    fill_named_field(pid, "Primary key", "Ops encrypted");
    click_named_button(pid, "Save host binding");
    wait_for_control(pid, "Unlock");
    click_named_button(pid, "Unlock");
    click_named_button(pid, "Unlock key");

    let mut runtime = Vec::new();
    let unlocked = wait_until(Duration::from_secs(6), || {
        runtime = runtime_key_files(&app.home.next_dir());
        runtime.len() == 1
    });
    assert!(
        unlocked,
        "an encrypted key unlocks with the master key when no passphrase is entered"
    );

    click_named_button(pid, "Close");
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains(runtime[0].to_str().unwrap()),
        "the master-key unlock lets the session use the key, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "unlocking with the master key does not write the SSH config"
    );
}

#[test]
fn unlocking_a_key_without_a_passphrase_or_master_key_fails_and_shows_the_failure() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let passphrase = test_secret();

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Unlock");
    click_named_button(pid, "Unlock");
    click_named_button(pid, "Unlock key");

    let text = wait_for_text(pid, "passphraseorthemasterkey");
    assert!(
        text.contains("passphraseorthemasterkey"),
        "unlocking without a passphrase or master key shows the failure, got: {text}"
    );
    assert!(
        runtime_key_files(&app.home.next_dir()).is_empty(),
        "a failed unlock writes no runtime file"
    );
    let tree = accessibility_tree(pid);
    assert!(
        tree.contains("Unlock"),
        "the key stays locked after a failed unlock, tree: {tree}"
    );
}

#[test]
fn an_encrypted_key_unlocks_with_the_existing_master_key_file() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let master_key = test_secret();
    fs::write(
        home.ssh_dir().join("nosuckshell.master.key"),
        format!("{master_key}\n"),
    )
    .expect("existing master key file");
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Unlock");
    click_named_button(pid, "Unlock");
    click_named_button(pid, "Unlock key");

    let unlocked = wait_until(Duration::from_secs(6), || {
        runtime_key_files(&app.home.next_dir()).len() == 1
    });
    assert!(
        unlocked,
        "an encrypted key unlocks with the existing master key file"
    );
    assert!(
        app.home.ssh_dir().join("nosuckshell.master.key").is_file(),
        "the existing master key file is left in place"
    );
}

fn close_window(pid: u32) {
    let window = wait_for_window(pid);
    let address = window
        .get("address")
        .and_then(|v| v.as_str())
        .expect("address");
    let status = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.window.close({{ window = 'address:{address}' }})"),
        ])
        .status()
        .expect("close window");
    assert!(status.success(), "close the NoSuckShell Next window");
}

#[test]
fn closing_the_app_removes_the_runtime_key_file() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let private_key = generate_private_key(&home.path().join("ops-encrypted-key"));
    let passphrase = test_secret();

    let mut app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add encrypted key");
    click_named_button(pid, "Add encrypted key");
    fill_named_field(pid, "Key name", "Ops encrypted");
    paste_named_field(pid, "Private key", &private_key);
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Save encrypted key");
    wait_for_control(pid, "Unlock");
    click_named_button(pid, "Unlock");
    fill_named_field(pid, "Passphrase", &passphrase);
    click_named_button(pid, "Unlock key");
    let unlocked = wait_until(Duration::from_secs(6), || {
        runtime_key_files(&app.home.next_dir()).len() == 1
    });
    assert!(unlocked, "unlocking a key writes a runtime file");
    let next_dir = app.home.next_dir();

    close_window(pid);
    let exited = wait_until(Duration::from_secs(8), || {
        app.child.try_wait().ok().flatten().is_some()
    });
    assert!(exited, "closing the window ends the app");
    assert!(
        runtime_key_files(&next_dir).is_empty(),
        "closing the app removes the runtime key file"
    );
}

#[test]
fn a_session_uses_the_primary_key_of_the_linked_user_when_the_binding_has_none() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let spare = home.path().join("spare-key");
    let primary = home.path().join("user-primary-key");
    fs::write(&spare, "spare\n").expect("spare key");
    fs::write(&primary, "primary\n").expect("primary key");
    write_store(
        &home,
        &format!(
            r#"{{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {{
    "ops-lead": {{
      "id": "ops-lead",
      "name": "Ops lead",
      "username": "ops",
      "hostName": "",
      "proxyJump": "",
      "keyRefs": [
        {{ "keyId": "spare", "usage": "secondary" }},
        {{ "keyId": "user-main", "usage": "primary" }}
      ],
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }}
  }},
  "groups": {{}},
  "keys": {{
    "spare": {{
      "type": "path",
      "id": "spare",
      "name": "Spare",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }},
    "user-main": {{
      "type": "path",
      "id": "user-main",
      "name": "User main",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }}
  }},
  "tags": {{}},
  "hostBindings": {{
    "harbor": {{
      "userId": "ops-lead",
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }}
  }}
}}"#,
            spare.display(),
            primary.display()
        ),
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains(primary.to_str().unwrap()),
        "the session uses the primary key of the linked user, got: {argv}"
    );
    assert!(
        !argv.contains(spare.to_str().unwrap()),
        "the other user keys are not also passed, got: {argv}"
    );
}

#[test]
fn a_session_uses_the_first_key_when_no_primary_key_is_set() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let first = home.path().join("first-key");
    let second = home.path().join("second-key");
    fs::write(&first, "first\n").expect("first key");
    fs::write(&second, "second\n").expect("second key");
    write_store(
        &home,
        &format!(
            r#"{{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {{}},
  "groups": {{}},
  "keys": {{
    "first": {{
      "type": "path",
      "id": "first",
      "name": "First",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }},
    "second": {{
      "type": "path",
      "id": "second",
      "name": "Second",
      "identityFilePath": "{}",
      "tagIds": [],
      "createdAt": 1,
      "updatedAt": 1
    }}
  }},
  "tags": {{}},
  "hostBindings": {{
    "harbor": {{
      "userId": null,
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [
        {{ "keyId": "first", "usage": "secondary" }},
        {{ "keyId": "second", "usage": "secondary" }}
      ],
      "proxyJump": "",
      "legacyProxyCommand": ""
    }}
  }}
}}"#,
            first.display(),
            second.display()
        ),
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains(first.to_str().unwrap()),
        "the session uses the first key when no primary key is set, got: {argv}"
    );
    assert!(
        !argv.contains(second.to_str().unwrap()),
        "the later linked keys are not also passed, got: {argv}"
    );
}

#[test]
fn saving_a_host_binding_in_the_window_overrides_the_alias_without_writing_the_ssh_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add user");
    click_named_button(pid, "Add user");
    fill_named_field(pid, "Display name", "Ops lead");
    fill_named_field(pid, "SSH user", "ops");
    fill_named_field(pid, "HostName", "other.example");
    fill_named_field(pid, "ProxyJump", "jumpbox");
    click_named_button(pid, "Save user");
    wait_for_control(pid, "Ops lead");
    wait_for_control(pid, "Add host binding");
    click_named_button(pid, "Add host binding");
    fill_named_field(pid, "Host alias", "harbor");
    fill_named_field(pid, "User", "Ops lead");
    click_named_button(pid, "Save host binding");
    wait_for_control(pid, "harbor");
    click_named_button(pid, "Close");
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains("User=ops"),
        "the saved binding overrides the SSH user, got: {argv}"
    );
    assert!(
        argv.contains("HostName=other.example"),
        "the saved binding overrides HostName, got: {argv}"
    );
    assert!(
        argv.contains("ProxyJump=jumpbox"),
        "the saved binding overrides ProxyJump, got: {argv}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving a binding and a user does not write the SSH config"
    );
    assert!(
        !app.home.read_ssh_config().contains("Host other"),
        "saving a binding does not create a host"
    );
}

#[test]
fn a_binding_to_a_missing_user_or_key_keeps_the_remaining_fields_and_shows_the_missing_link() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  HostName 127.0.0.1\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);
    write_store(
        &home,
        r#"{
  "schemaVersion": 3,
  "updatedAt": 1,
  "users": {},
  "groups": {},
  "keys": {},
  "tags": {},
  "hostBindings": {
    "harbor": {
      "userId": "missing-user",
      "groupIds": [],
      "tagIds": [],
      "keyRefs": [{ "keyId": "missing-key", "usage": "primary" }],
      "proxyJump": "jumpbox",
      "legacyProxyCommand": ""
    }
  }
}"#,
    );
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with(home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.contains("ProxyJump=jumpbox"),
        "the remaining binding fields are still used, got: {argv}"
    );
    assert!(
        !argv.contains("missing-key") && !argv.contains("-i"),
        "a missing key is not replaced, got: {argv}"
    );
    let text = wait_for_text(pid, "missinguser");
    assert!(
        text.contains("missinguser") || text.contains("missingkey"),
        "the missing link is shown, got: {text}"
    );
}

#[test]
fn a_binding_belongs_only_to_an_alias_already_in_the_ssh_config() {
    let _accessibility = AccessibilitySession::enable();
    let original = "Host harbor\n  User deploy\n";
    let home = IsolatedHome::new();
    home.write_ssh_config(original);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add host binding");
    click_named_button(pid, "Add host binding");
    fill_named_field(pid, "Host alias", "ghost");
    click_named_button(pid, "Save host binding");
    let text = wait_for_text(pid, "alreadyinthesshconfig");
    assert!(
        text.contains("alreadyinthesshconfig"),
        "a binding needs an alias already in the SSH config, got: {text}"
    );
    assert_eq!(
        app.home.read_ssh_config(),
        original,
        "saving a binding does not create a host"
    );
    let store = fs::read_to_string(app.home.next_dir().join("nosuckshell.store.v1.json"))
        .unwrap_or_default();
    assert!(
        !store.contains("ghost"),
        "a binding is not stored for an unknown alias, got: {store}"
    );
}

#[test]
fn the_identity_store_file_is_readable_only_by_the_user() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    click_named_button(pid, "Identity Store");
    wait_for_control(pid, "Add user");
    click_named_button(pid, "Add user");
    fill_named_field(pid, "Display name", "Ops lead");
    fill_named_field(pid, "SSH user", "ops");
    click_named_button(pid, "Save user");
    wait_for_control(pid, "Ops lead");

    let store_path = app.home.next_dir().join("nosuckshell.store.v1.json");
    let mode = fs::metadata(&store_path)
        .expect("Identity Store metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        mode, 0o600,
        "the Identity Store file is readable only by the user"
    );
    assert!(
        !app.home.next_dir().join("nosuckshell.master.key").exists()
            && !app.home.ssh_dir().join("nosuckshell.master.key").exists(),
        "the app does not invent a new master key"
    );
}
