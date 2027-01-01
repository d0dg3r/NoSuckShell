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

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-broadcast-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-broadcast-{pid}-padded.png"));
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
    // Window chrome is large enough for OCR without the session-view boost, and
    // that boost drops the target count.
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
}

struct RunningApp {
    child: Child,
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_app(home: &IsolatedHome, shell: Option<&str>) -> RunningApp {
    start_app_with_path(home, None, shell)
}

fn start_app_with_path(home: &IsolatedHome, path: Option<&str>, shell: Option<&str>) -> RunningApp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"));
    command
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .env_remove("SSH_AUTH_SOCK")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    if let Some(shell) = shell {
        command.env("SHELL", shell);
    }
    let child = command.spawn().expect("start nosuckshell-next");
    RunningApp { child }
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
        .expect("activate host action");
    String::from_utf8_lossy(&output.stdout).contains("ACTIVATED")
}

fn activate_control(pid: u32, name: &str) -> bool {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
wanted = sys.argv[2]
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

def walk(node, depth):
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
        .args(["-c", script, &pid.to_string(), name])
        .output()
        .expect("activate control");
    String::from_utf8_lossy(&output.stdout).contains("ACTIVATED")
}

fn control_is_reachable(pid: u32, name: &str) -> bool {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
wanted = sys.argv[2]
Atspi.init()

def walk(node, depth):
    if node is None or depth > 24:
        return False
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return False
    if wanted in name or name == wanted:
        return True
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
        print("FOUND")
        sys.exit(0)
print("MISSING")
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), name])
        .output()
        .expect("find control");
    String::from_utf8_lossy(&output.stdout).contains("FOUND")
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

fn session_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-broadcast-session-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!(
        "nosuckshell-next-broadcast-session-{pid}-padded.png"
    ));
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
    let readable =
        std::env::temp_dir().join(format!("nosuckshell-next-broadcast-session-{pid}-ocr.png"));
    let boost = Command::new("magick")
        .args([
            padded.to_str().unwrap(),
            "-colorspace",
            "gray",
            "-contrast-stretch",
            "0.2%x0.2%",
            "-resize",
            "200%",
            readable.to_str().unwrap(),
        ])
        .status()
        .expect("prepare the window capture for reading");
    assert!(
        boost.success() && readable.is_file(),
        "prepare the window capture for reading"
    );
    let ocr = Command::new("tesseract")
        .args([readable.to_str().unwrap(), "stdout", "--psm", "6"])
        .output()
        .expect("tesseract");
    String::from_utf8_lossy(&ocr.stdout)
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn wait_for_session_text(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = session_text(pid);
        text.contains(needle)
    });
    assert!(seen, "session view shows {needle}, got: {text}");
    text
}

fn start_local_session(pid: u32) {
    focus_window(pid);
    let started = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Local session")
    });
    assert!(started, "start a local session");
}

fn type_session_line(pid: u32, line: &str) {
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let status = Command::new("wtype")
        .args(["-d", "20", line])
        .status()
        .expect("type into the session view");
    assert!(status.success(), "type into the session view");
    let enter = Command::new("wtype")
        .args(["-k", "Return"])
        .status()
        .expect("send return");
    assert!(enter.success(), "send return to the session view");
}

fn write_session_standin(path: &Path, marker: &str) {
    fs::write(
        path,
        format!(
            "#!/bin/sh\nprintf '{marker}\\n'\nwhile IFS= read -r line; do\n  printf '{marker}GOT:%s\\n' \"$line\"\ndone\n"
        ),
    )
    .expect("session stand-in");
    let mut permissions = fs::metadata(path).expect("stand-in metadata").permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions).expect("stand-in mode");
}

fn turn_on_broadcast(pid: u32) {
    let turned_on = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Turn on broadcast")
    });
    assert!(turned_on, "turn broadcast on");
    wait_for_text(pid, "broadcaston");
}

#[test]
fn broadcast_on_or_off_and_the_number_of_targets_stay_visible() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let app = start_app(&home, None);
    let pid = app.child.id();
    wait_for_window(pid);

    let text = wait_for_text(pid, "broadcastoff");
    assert!(
        text.contains("broadcastoff"),
        "broadcast off stays visible, got: {text}"
    );
    assert!(
        wait_until(Duration::from_secs(4), || control_is_reachable(
            pid,
            "Targets 0"
        )),
        "the number of targets stays visible"
    );
    assert!(
        control_is_reachable(pid, "Turn on broadcast"),
        "the broadcast control is reachable"
    );

    let turned_on = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Turn on broadcast")
    });
    assert!(turned_on, "turn broadcast on");
    let on_text = wait_for_text(pid, "broadcaston");
    assert!(
        on_text.contains("broadcaston"),
        "broadcast on stays visible, got: {on_text}"
    );
    assert!(
        wait_until(Duration::from_secs(4), || control_is_reachable(
            pid,
            "Targets 0"
        )),
        "the number of targets stays visible while broadcast is on"
    );
}

#[test]
fn with_broadcast_on_and_no_target_selected_input_stays_on_the_origin() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);

    type_session_line(pid, "stayhere");
    let text = wait_for_session_text(pid, "origingotstayhere");
    assert!(
        text.contains("origingotstayhere"),
        "with broadcast on and no target selected, input stays on the origin, got: {text}"
    );
    assert!(
        wait_until(Duration::from_secs(4), || control_is_reachable(
            pid,
            "Targets 0"
        )),
        "with no target selected the target count stays zero"
    );
}

#[test]
fn turning_broadcast_off_clears_the_targets_and_a_restart_starts_with_broadcast_off() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);

    let selected = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Set target")
    });
    assert!(selected, "select the origin session as a broadcast target");
    let counted = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 1")
    });
    assert!(
        counted,
        "selecting a target updates the visible target count"
    );

    let turned_off = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Turn off broadcast")
    });
    assert!(turned_off, "turn broadcast off");
    let off = wait_for_text(pid, "broadcastoff");
    let cleared = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 0")
    });
    assert!(
        off.contains("broadcastoff") && cleared,
        "turning broadcast off clears the targets, got: {off}"
    );

    drop(app);
    let restarted = start_app(&home, Some(standin.to_str().unwrap()));
    let restart_pid = restarted.child.id();
    wait_for_window(restart_pid);
    let restart = wait_for_text(restart_pid, "broadcastoff");
    let restart_targets = wait_until(Duration::from_secs(4), || {
        control_is_reachable(restart_pid, "Targets 0")
    });
    assert!(
        restart.contains("broadcastoff") && restart_targets,
        "a restart starts with broadcast off, got: {restart}"
    );

    let saved = walk_for_broadcast_state(&home.next_dir());
    assert!(
        saved.is_empty(),
        "broadcast mode and targets are not saved, found: {saved:?}"
    );
}

fn select_origin_as_target(pid: u32) {
    let selected = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Set target")
    });
    assert!(selected, "select the origin session as a broadcast target");
    let counted = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 1")
    });
    assert!(
        counted,
        "selecting a target updates the visible target count"
    );
}

#[test]
fn with_broadcast_on_and_the_origin_selected_typing_reaches_the_origin() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);
    select_origin_as_target(pid);

    type_session_line(pid, "keeporigin");
    let text = wait_for_session_text(pid, "origingotkeeporigin");
    assert!(
        text.contains("origingotkeeporigin"),
        "when the origin is also a target, typing reaches the origin, got: {text}"
    );
}

#[test]
fn a_saved_ssh_session_may_originate_broadcast_and_may_be_a_target() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    fs::write(
        old_dir.join("ssh-path.json"),
        format!(
            "{{\"sshDirOverride\":\"{}\"}}",
            chosen.to_str().expect("ssh directory path")
        ),
    )
    .expect("ssh directory choice");
    fs::write(
        chosen.join("config"),
        "Host harbor\n  HostName 127.0.0.1\n  User joe\n",
    )
    .expect("ssh config");
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin).expect("stand-in directory");
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    )
    .expect("ssh stand-in");
    let mut permissions = fs::metadata(&ssh).expect("stand-in metadata").permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&ssh, permissions).expect("stand-in mode");

    let app = start_app_with_path(
        &home,
        Some(&format!("{}:/usr/bin:/bin", bin.display())),
        None,
    );
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    focus_window(pid);
    let started = wait_until(Duration::from_secs(8), || {
        activate_host_action(pid, "harbor", "Connect")
    });
    assert!(started, "start the saved host harbor");
    wait_for_session_text(pid, "remoteopen");
    turn_on_broadcast(pid);
    type_session_line(pid, "sshstay");
    let stayed = wait_for_session_text(pid, "essiongotsshstay");
    assert!(
        stayed.contains("essiongotsshstay"),
        "with broadcast on and no target, a saved SSH session keeps its input, got: {stayed}"
    );

    select_origin_as_target(pid);
    type_session_line(pid, "sshtarget");
    let reached = wait_for_session_text(pid, "essiongotsshtarget");
    assert!(
        reached.contains("essiongotsshtarget"),
        "a saved SSH session may be a broadcast target, got: {reached}"
    );
}

#[test]
fn all_visible_sets_the_visible_session_as_a_target_and_clear_targets_clears_them() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);

    let selected = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "All visible")
    });
    assert!(selected, "All visible sets the visible session as a target");
    let counted = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 1")
    });
    assert!(counted, "All visible updates the visible target count");

    let cleared = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Clear targets")
    });
    assert!(cleared, "clear the broadcast targets");
    let zero = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 0")
    });
    assert!(zero, "clearing targets leaves the visible count at zero");
}

#[test]
fn turning_broadcast_off_sends_later_typing_back_to_the_origin() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);
    select_origin_as_target(pid);

    let turned_off = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Turn off broadcast")
    });
    assert!(turned_off, "turn broadcast off");
    wait_for_text(pid, "broadcastoff");
    let cleared = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, "Targets 0")
    });
    assert!(cleared, "turning broadcast off clears the targets");

    type_session_line(pid, "afteroff");
    let text = wait_for_session_text(pid, "origingotafteroff");
    assert!(
        text.contains("origingotafteroff"),
        "after broadcast is turned off, typing stays on the origin, got: {text}"
    );
}

#[test]
fn sanitized_paste_from_the_origin_stays_on_the_origin_until_a_target_is_selected() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);

    let copied = Command::new("sh")
        .args(["-c", "printf 'paste\\001clean\\n' | wl-copy"])
        .status()
        .expect("copy paste text");
    assert!(copied.success(), "copy paste text");
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let pasted = Command::new("wtype")
        .args([
            "-M", "ctrl", "-M", "shift", "v", "-m", "shift", "-m", "ctrl",
        ])
        .status()
        .expect("paste into the session view");
    assert!(pasted.success(), "paste into the session view");
    let text = wait_for_session_text(pid, "origingotpasteclean");
    assert!(
        text.contains("origingotpasteclean"),
        "sanitized paste stays on the origin when no target is selected, got: {text}"
    );
}

#[test]
fn sanitized_paste_reaches_the_origin_when_the_origin_is_a_broadcast_target() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("origin-shell");
    write_session_standin(&standin, "ORIGIN");
    let app = start_app(&home, Some(standin.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    wait_for_session_text(pid, "origin");
    turn_on_broadcast(pid);
    select_origin_as_target(pid);

    let copied = Command::new("sh")
        .args(["-c", "printf 'paste\\001clean\\n' | wl-copy"])
        .status()
        .expect("copy paste text");
    assert!(copied.success(), "copy paste text");
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let pasted = Command::new("wtype")
        .args([
            "-M", "ctrl", "-M", "shift", "v", "-m", "shift", "-m", "ctrl",
        ])
        .status()
        .expect("paste into the session view");
    assert!(pasted.success(), "paste into the session view");
    let text = wait_for_session_text(pid, "origingotpasteclean");
    assert!(
        text.contains("origingotpasteclean"),
        "sanitized paste reaches the origin when the origin is a target, got: {text}"
    );
}

#[test]
fn trust_host_confirms_only_the_session_that_asked_while_broadcast_is_on() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    fs::write(
        old_dir.join("ssh-path.json"),
        format!(
            "{{\"sshDirOverride\":\"{}\"}}",
            chosen.to_str().expect("ssh directory path")
        ),
    )
    .expect("ssh directory choice");
    fs::write(
        chosen.join("config"),
        "Host harbor\n  HostName 127.0.0.1\n  User joe\n",
    )
    .expect("ssh config");
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin).expect("stand-in directory");
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\nprintf 'ED25519 fingerprint SHA256:standingin\\n'\nprintf 'Are you sure you want to continue connecting?\\n'\nIFS= read -r answer\ncase \"$answer\" in\n  yes|YES) printf 'REMOTEOPEN\\n' ;;\n  *) printf 'REFUSED\\n'; exit 1 ;;\nesac\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    )
    .expect("ssh stand-in");
    let mut permissions = fs::metadata(&ssh).expect("stand-in metadata").permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&ssh, permissions).expect("stand-in mode");

    let app = start_app_with_path(
        &home,
        Some(&format!("{}:/usr/bin:/bin", bin.display())),
        None,
    );
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    turn_on_broadcast(pid);
    focus_window(pid);
    let started = wait_until(Duration::from_secs(8), || {
        activate_host_action(pid, "harbor", "Connect")
    });
    assert!(started, "start the saved host harbor");
    wait_for_session_text(pid, "sha256");
    select_origin_as_target(pid);
    let trusted = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Trust host")
    });
    assert!(trusted, "Trust host is offered for the host-key question");
    let text = wait_for_session_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "Trust host confirms the session that asked, got: {text}"
    );
}

fn walk_for_broadcast_state(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk_for_broadcast_state(&path));
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let lower = text.to_lowercase();
        if lower.contains("broadcast") {
            found.push(path.display().to_string());
        }
    }
    found
}

/// Each session writes what it receives to its own file: `1` for the first session, `2` for the next.
const RECORDING: &str = "n=1; while ! mkdir \"$HOME/open-$n\" 2>/dev/null; do n=$((n+1)); done\n\
    echo $$ > \"$HOME/pid-$n\"; : > \"$HOME/got-$n\"\n";
const RECORD_LINES: &str =
    "while IFS= read -r line; do printf '%s\\n' \"$line\" >> \"$HOME/got-$n\"; done\n";

fn write_script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).expect("stand-in");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("stand-in mode");
}

fn received(home: &IsolatedHome, session: usize) -> String {
    fs::read_to_string(home.path().join(format!("got-{session}"))).unwrap_or_default()
}

fn wait_for_received(home: &IsolatedHome, session: usize, wanted: &str) {
    let arrived = wait_until(Duration::from_secs(8), || received(home, session) == wanted);
    assert!(
        arrived,
        "session {session} receives {wanted:?}, got: {:?}",
        received(home, session)
    );
}

fn press(pid: u32, name: &str) {
    let pressed = wait_until(Duration::from_secs(8), || activate_control(pid, name));
    assert!(pressed, "press {name}");
}

fn wait_for_targets(pid: u32, count: usize) {
    let shown = wait_until(Duration::from_secs(4), || {
        control_is_reachable(pid, &format!("Targets {count}"))
    });
    assert!(shown, "{count} targets are shown");
}

/// Local sessions side by side. The last one has the keyboard.
fn start_recording_sessions(home: &IsolatedHome, count: usize) -> (RunningApp, u32) {
    let shell = home.path().join("recording-shell");
    write_script(&shell, &format!("{RECORDING}{RECORD_LINES}"));
    let app = start_app(home, Some(shell.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    for session in 1..=count {
        let open = wait_until(Duration::from_secs(8), || {
            home.path().join(format!("got-{session}")).exists()
        });
        assert!(open, "session {session} is open");
        if session < count {
            press(pid, "Split");
        }
    }
    thread::sleep(Duration::from_millis(400));
    (app, pid)
}

#[test]
fn typing_reaches_the_target_and_the_origin_only_when_it_is_a_target() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_app, pid) = start_recording_sessions(&home, 2);

    press(pid, "Turn on broadcast");
    type_session_line(pid, "origin");
    wait_for_received(&home, 2, "origin\n");
    assert_eq!(received(&home, 1), "", "without a target the input stays on the origin");

    // The first pane offers the first control.
    press(pid, "Set target");
    wait_for_targets(pid, 1);
    type_session_line(pid, "target");
    wait_for_received(&home, 1, "target\n");
    assert_eq!(received(&home, 2), "origin\n", "the origin is no target");

    press(pid, "All visible");
    wait_for_targets(pid, 2);
    type_session_line(pid, "both");
    wait_for_received(&home, 1, "target\nboth\n");
    wait_for_received(&home, 2, "origin\nboth\n");

    press(pid, "Turn off broadcast");
    wait_for_targets(pid, 0);
    type_session_line(pid, "off");
    wait_for_received(&home, 2, "origin\nboth\noff\n");
    assert_eq!(received(&home, 1), "target\nboth\n", "broadcast is off");
}

#[test]
fn a_paste_reaches_the_target_without_control_characters() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_app, pid) = start_recording_sessions(&home, 2);
    press(pid, "Turn on broadcast");
    press(pid, "Set target");
    wait_for_targets(pid, 1);
    let copied = Command::new("sh")
        .args(["-c", "printf 'paste\\001clean\\033\\n' | wl-copy"])
        .status()
        .expect("copy paste text");
    assert!(copied.success(), "copy paste text");
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let pasted = Command::new("wtype")
        .args(["-M", "ctrl", "-M", "shift", "v", "-m", "shift", "-m", "ctrl"])
        .status()
        .expect("paste");
    assert!(pasted.success(), "paste into the origin");
    wait_for_received(&home, 1, "pasteclean\n");
    assert_eq!(received(&home, 2), "", "the origin is no target");
}

#[test]
fn a_duplicate_is_no_target_and_a_closed_session_is_none_any_longer() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_app, pid) = start_recording_sessions(&home, 1);
    press(pid, "Turn on broadcast");
    press(pid, "Set target");
    wait_for_targets(pid, 1);
    press(pid, "Split");
    let open = wait_until(Duration::from_secs(8), || home.path().join("got-2").exists());
    assert!(open, "the duplicate is open");
    wait_for_targets(pid, 1);
    thread::sleep(Duration::from_millis(400));
    type_session_line(pid, "source");
    wait_for_received(&home, 1, "source\n");
    assert_eq!(received(&home, 2), "", "the duplicate is no target");

    press(pid, "Close session");
    wait_for_targets(pid, 0);
}

#[test]
fn a_failed_target_is_shown_and_the_others_still_receive() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_app, pid) = start_recording_sessions(&home, 3);
    press(pid, "Turn on broadcast");
    press(pid, "All visible");
    wait_for_targets(pid, 3);
    let first = fs::read_to_string(home.path().join("pid-1")).expect("first session");
    let ended = Command::new("kill").arg(first.trim()).status().expect("kill");
    assert!(ended.success(), "end the first session");
    thread::sleep(Duration::from_millis(500));

    type_session_line(pid, "others");
    wait_for_received(&home, 2, "others\n");
    wait_for_received(&home, 3, "others\n");
    wait_for_targets(pid, 2);
    assert!(
        control_is_reachable(pid, "Broadcast could not send input to Local session."),
        "the failure stays visible"
    );
}

#[test]
fn trust_host_answers_only_the_session_that_asked() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    fs::write(
        home.path().join(".ssh/config"),
        "Host harbor\n  HostName 127.0.0.1\n  User joe\n",
    )
    .expect("ssh config");
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin).expect("stand-in directory");
    write_script(
        &bin.join("ssh"),
        &format!(
            "{RECORDING}printf 'ED25519 key fingerprint is SHA256:abc.\\nContinue (yes/no)? '\n{RECORD_LINES}"
        ),
    );
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let app = start_app_with_path(&home, Some(&path), None);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    let started = wait_until(Duration::from_secs(8), || {
        activate_host_action(pid, "harbor", "Connect")
    });
    assert!(started, "start the saved host harbor");
    wait_for_session_text(pid, "trusthost");
    press(pid, "Split");
    let open = wait_until(Duration::from_secs(8), || home.path().join("got-2").exists());
    assert!(open, "the second session asks too");
    press(pid, "Turn on broadcast");
    press(pid, "All visible");
    wait_for_targets(pid, 2);

    press(pid, "Trust host");
    wait_for_received(&home, 1, "yes\n");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(received(&home, 2), "", "the other session still asks");
    press(pid, "Trust host");
    wait_for_received(&home, 2, "yes\n");
    assert_eq!(received(&home, 1), "yes\n", "the first session is not answered twice");
}

#[test]
fn a_middle_click_pastes_into_the_targets() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_app, pid) = start_recording_sessions(&home, 2);
    press(pid, "Turn on broadcast");
    press(pid, "Set target");
    wait_for_targets(pid, 1);
    let copied = Command::new("sh")
        .args(["-c", "printf 'middle\\001paste\\n' | wl-copy --primary"])
        .status()
        .expect("select paste text");
    assert!(copied.success(), "select paste text");
    let window = wait_for_window(pid);
    let number = |field: &str, index: usize| window[field][index].as_i64().expect("window area");
    // The second session is at the right, and the broadcast bar is below it.
    let x = number("at", 0) + number("size", 0) - 60;
    let y = number("at", 1) + number("size", 1) / 2;
    let moved = Command::new("hyprctl")
        .args(["dispatch", &format!("hl.dsp.cursor.move({{ x = {x}, y = {y} }})")])
        .status()
        .expect("move the pointer");
    assert!(moved.success(), "move the pointer");
    thread::sleep(Duration::from_millis(150));
    let clicked = Command::new("ydotool")
        .args(["click", "0xC2"])
        .status()
        .expect("middle click");
    assert!(clicked.success(), "middle click");
    wait_for_received(&home, 1, "middlepaste\n");
    assert_eq!(received(&home, 2), "", "the clicked session is no target");
}
