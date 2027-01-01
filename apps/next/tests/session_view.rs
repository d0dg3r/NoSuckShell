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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-session-view-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-session-view-{pid}-padded.png"));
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
        std::env::temp_dir().join(format!("nosuckshell-next-session-view-{pid}-ocr.png"));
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

}

struct RunningApp {
    child: Child,
    _home: IsolatedHome,
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_app_with_path(home: IsolatedHome, path: Option<&str>) -> RunningApp {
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
    let child = command.spawn().expect("start nosuckshell-next");
    RunningApp {
        child,
        _home: home,
    }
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
        .expect("activate control");
    String::from_utf8_lossy(&output.stdout).contains("ACTIVATED")
}

fn start_saved_host(pid: u32, alias: &str) {
    focus_window(pid);
    let started = wait_until(Duration::from_secs(8), || {
        activate_host_action(pid, alias, "Connect")
    });
    assert!(started, "start the saved host {alias}");
}

fn write_saved_host(ssh_dir: &Path, alias: &str, port: u16) {
    let config = format!(
        "Host {alias}\n  HostName 127.0.0.1\n  Port {port}\n  User {}\n  IdentityFile {}\n  IdentitiesOnly yes\n",
        std::env::var("USER").unwrap_or_else(|_| "joe".to_string()),
        ssh_dir.join("id_test").display(),
    );
    fs::write(ssh_dir.join("config"), config).expect("ssh config");
}

fn choose_ssh_directory(home: &IsolatedHome, ssh_dir: &Path) {
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    fs::write(
        old_dir.join("ssh-path.json"),
        format!(
            "{{\"sshDirOverride\":\"{}\"}}",
            ssh_dir.to_str().expect("ssh directory path")
        ),
    )
    .expect("ssh directory choice");
}

fn wait_for_text(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains(needle)
    });
    assert!(seen, "session view shows {needle}, got: {text}");
    text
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

fn echoing_ssh_logged(dir: &Path, log: Option<&Path>) -> String {
    let log_line = log
        .map(|path| format!("printf '%s\\n' \"$line\" >> '{}'\n  ", path.display()))
        .unwrap_or_default();
    write_ssh_standin(
        dir,
        &format!(
            "#!/bin/sh\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  {log_line}printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n"
        ),
    )
}

fn open_echo_session_logged(home: IsolatedHome, log: Option<&Path>) -> RunningApp {
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = echoing_ssh_logged(&home.path().join("bin"), log);
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    app
}

struct SavedClipboard {
    clipboard: Option<String>,
    primary: Option<String>,
}

impl SavedClipboard {
    fn capture() -> Self {
        Self {
            clipboard: read_wl_paste(false),
            primary: read_wl_paste(true),
        }
    }
}

impl Drop for SavedClipboard {
    fn drop(&mut self) {
        restore_wl_paste(false, self.clipboard.as_deref());
        restore_wl_paste(true, self.primary.as_deref());
    }
}

fn read_wl_paste(primary: bool) -> Option<String> {
    let mut command = Command::new("wl-paste");
    command.args(["-n"]);
    if primary {
        command.arg("-p");
    }
    let output = command.output().ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

fn restore_wl_paste(primary: bool, text: Option<&str>) {
    let mut command = Command::new("wl-copy");
    if primary {
        command.arg("--primary");
    }
    if let Some(text) = text {
        let mut child = command.stdin(Stdio::piped()).spawn().expect("restore clipboard");
        use std::io::Write;
        let _ = child
            .stdin
            .as_mut()
            .expect("clipboard stdin")
            .write_all(text.as_bytes());
        let _ = child.wait();
    } else {
        let _ = command.arg("--clear").status();
    }
}

fn set_clipboard(text: &str) {
    set_selection(false, text);
}

fn set_primary(text: &str) {
    set_selection(true, text);
}

fn set_selection(primary: bool, text: &str) {
    let mut command = Command::new("wl-copy");
    if primary {
        command.arg("--primary");
    }
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .expect("set selection");
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .expect("selection stdin")
        .write_all(text.as_bytes())
        .expect("write selection");
    let status = child.wait().expect("selection wait");
    assert!(status.success(), "set the selection");
}

fn window_point(pid: u32, dx: i32, dy: i32) -> (i32, i32) {
    let window = wait_for_window(pid);
    let at = window.get("at").and_then(|v| v.as_array()).expect("window position");
    let x = at[0].as_i64().expect("window x") as i32 + dx;
    let y = at[1].as_i64().expect("window y") as i32 + dy;
    (x, y)
}

fn move_pointer(x: i32, y: i32) {
    let status = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.cursor.move({{ x = {x}, y = {y} }})"),
        ])
        .status()
        .expect("move the pointer");
    assert!(status.success(), "move the pointer");
}

fn float_window(pid: u32) {
    focus_window(pid);
    let float = Command::new("hyprctl")
        .args(["dispatch", "hl.dsp.window.float({ action = 'enable' })"])
        .status()
        .expect("float window");
    assert!(float.success(), "float the NoSuckShell Next window");
}

fn point_at_session_view(pid: u32) {
    let window = wait_for_window(pid);
    let size = window.get("size").and_then(|v| v.as_array()).expect("window size");
    let width = size[0].as_i64().expect("window width") as i32;
    let height = size[1].as_i64().expect("window height") as i32;
    let (x, y) = window_point(pid, width / 2 + 80, height / 2);
    move_pointer(x, y);
    thread::sleep(Duration::from_millis(150));
}

fn middle_click_session_view() {
    let clicked = Command::new("ydotool")
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .args(["click", "0xC2"])
        .status()
        .expect("middle-click the session view");
    assert!(clicked.success(), "middle-click the session view");
}

fn paste_with_ctrl_shift_v(pid: u32) {
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let status = Command::new("wtype")
        .args(["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"])
        .status()
        .expect("paste into the session view");
    assert!(status.success(), "paste into the session view");
}

#[test]
fn pasted_clipboard_text_reaches_the_session() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let log = home.path().join("session-in");
    let app = open_echo_session_logged(home, Some(&log));
    let pid = app.child.id();
    set_clipboard("pasteline");
    paste_with_ctrl_shift_v(pid);
    let enter = Command::new("wtype")
        .args(["-k", "Return"])
        .status()
        .expect("send return");
    assert!(enter.success(), "send return after paste");
    let mut received = String::new();
    let arrived = wait_until(Duration::from_secs(8), || {
        received = fs::read_to_string(&log).unwrap_or_default();
        received.lines().any(|line| line == "pasteline")
    });
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("pasteline")
    });
    assert!(
        arrived,
        "pasted clipboard text reaches the session, remote got {received:?}, view: {text}"
    );
    assert!(
        shown,
        "the session view shows the pasted text after the remote echoes it, got: {text}"
    );
}

fn paste_and_submit(pid: u32) {
    paste_with_ctrl_shift_v(pid);
    let enter = Command::new("wtype")
        .args(["-k", "Return"])
        .status()
        .expect("send return");
    assert!(enter.success(), "send return after paste");
}

fn wait_for_remote_line(log: &Path, line: &str) -> String {
    let mut received = String::new();
    let arrived = wait_until(Duration::from_secs(8), || {
        received = fs::read_to_string(log).unwrap_or_default();
        received.lines().any(|got| got == line)
    });
    assert!(
        arrived,
        "the session receives {line}, remote got {received:?}"
    );
    received
}

#[test]
fn pasted_text_is_sanitized_before_the_session_receives_it() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let log = home.path().join("session-in");
    let app = open_echo_session_logged(home, Some(&log));
    let pid = app.child.id();
    set_clipboard("sa\u{0007}fe\u{0001}line");
    paste_and_submit(pid);
    wait_for_remote_line(&log, "safeline");
    let shown = wait_until(Duration::from_secs(8), || visible_text(pid).contains("safeline"));
    assert!(shown, "the session view shows the sanitized paste");

    set_clipboard("drop\u{FFFD}me");
    paste_and_submit(pid);
    thread::sleep(Duration::from_millis(600));
    let received = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !received.lines().any(|line| line.contains("drop") || line.contains("me")),
        "a paste that is not text is not sent to the session, got {received:?}"
    );
}

#[test]
fn middle_click_pastes_the_primary_selection_into_the_session() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let log = home.path().join("session-in");
    let app = open_echo_session_logged(home, Some(&log));
    let pid = app.child.id();
    float_window(pid);
    thread::sleep(Duration::from_millis(200));
    point_at_session_view(pid);
    set_clipboard("clipboardonly");
    set_primary("middleline");
    middle_click_session_view();
    let enter = Command::new("wtype")
        .args(["-k", "Return"])
        .status()
        .expect("send return");
    assert!(enter.success(), "send return after middle-click paste");
    wait_for_remote_line(&log, "middleline");
    let shown = wait_until(Duration::from_secs(8), || {
        visible_text(pid).contains("middleline")
    });
    assert!(shown, "the session view shows the middle-click paste");
}

fn printing_ssh(dir: &Path, banner: &str) -> String {
    write_ssh_standin(
        dir,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' '{banner}'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n"
        ),
    )
}

fn open_printed_session(home: IsolatedHome, banner: &str) -> RunningApp {
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = printing_ssh(&home.path().join("bin"), banner);
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let shown: String = banner.chars().filter(char::is_ascii_alphanumeric).collect();
    wait_for_text(pid, &shown.to_lowercase());
    app
}

fn word_box(pid: u32, word: &str) -> (i32, i32, i32, i32) {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let size = window.get("size").and_then(|v| v.as_array()).expect("window size");
    let window_width = size[0].as_i64().expect("window width") as f64;
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-word-{pid}.png"));
    let mut grim_error = String::new();
    let captured = wait_until(Duration::from_secs(4), || {
        let output = Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output();
        match output {
            Ok(grim) => {
                grim_error = String::from_utf8_lossy(&grim.stderr).into_owned();
                grim.status.success() && shot.is_file()
            }
            Err(error) => {
                grim_error = error.to_string();
                false
            }
        }
    });
    assert!(captured, "capture the session view: {grim_error}");
    let identify = Command::new("magick")
        .args(["identify", "-format", "%w", shot.to_str().unwrap()])
        .output()
        .expect("measure the window capture");
    let shot_width: f64 = String::from_utf8_lossy(&identify.stdout)
        .trim()
        .parse()
        .expect("capture width");
    let scale = if window_width > 0.0 {
        shot_width / window_width
    } else {
        1.0
    };
    let ocr = Command::new("tesseract")
        .args([shot.to_str().unwrap(), "stdout", "--psm", "6", "tsv"])
        .output()
        .expect("read the session view");
    let wanted = word.to_lowercase();
    let text = String::from_utf8_lossy(&ocr.stdout);
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let seen = cols[11]
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        if seen != wanted {
            continue;
        }
        let left: f64 = cols[6].parse().unwrap_or(0.0);
        let top: f64 = cols[7].parse().unwrap_or(0.0);
        let width: f64 = cols[8].parse().unwrap_or(0.0);
        let height: f64 = cols[9].parse().unwrap_or(0.0);
        let at = window.get("at").and_then(|v| v.as_array()).expect("window position");
        let origin_x = at[0].as_i64().expect("window x") as f64;
        let origin_y = at[1].as_i64().expect("window y") as f64;
        let x = (origin_x + left / scale) as i32;
        let y = (origin_y + (top + height / 2.0) / scale) as i32;
        let end_x = (origin_x + (left + width) / scale) as i32;
        return (x, y, end_x, y);
    }
    panic!("session view shows the word {word}");
}

fn ydotool(args: &[&str]) {
    let done = Command::new("ydotool")
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .args(args)
        .status()
        .expect("move the mouse");
    assert!(done.success(), "ydotool {args:?}");
}

fn drag_across(start: (i32, i32), end: (i32, i32)) {
    move_pointer(start.0, start.1);
    thread::sleep(Duration::from_millis(120));
    let down = Command::new("ydotool")
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .args(["click", "0x40"])
        .status()
        .expect("press the left button");
    assert!(down.success(), "press the left button");
    thread::sleep(Duration::from_millis(120));
    // Only real motion drags. Setting the pointer would only jump.
    for step in 1..=6 {
        let x = start.0 + (end.0 - start.0) * step / 6;
        ydotool(&["mousemove", "-a", "-x", &x.to_string(), "-y", &end.1.to_string()]);
        thread::sleep(Duration::from_millis(40));
    }
    thread::sleep(Duration::from_millis(120));
    let up = Command::new("ydotool")
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .args(["click", "0x80"])
        .status()
        .expect("release the left button");
    assert!(up.success(), "release the left button");
}

fn copy_with_ctrl_shift_c(pid: u32) {
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let status = Command::new("wtype")
        .args(["-M", "ctrl", "-M", "shift", "-k", "c", "-m", "shift", "-m", "ctrl"])
        .status()
        .expect("copy the session selection");
    assert!(status.success(), "copy the session selection");
}

#[test]
fn selected_session_text_can_be_copied_and_pasted() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let app = open_printed_session(home, "SELECTCOPY");
    let pid = app.child.id();
    float_window(pid);
    thread::sleep(Duration::from_millis(200));
    let (start_x, start_y, end_x, end_y) = word_box(pid, "SELECTCOPY");
    focus_window(pid);
    thread::sleep(Duration::from_millis(150));
    drag_across((start_x, start_y), (end_x, end_y));
    let primary = wait_until(Duration::from_secs(4), || {
        read_wl_paste(true).is_some_and(|text| text.to_lowercase().contains("selectcopy"))
    });
    assert!(primary, "the selection is ready for a middle click");
    set_clipboard("notselected");
    copy_with_ctrl_shift_c(pid);
    let mut copied = String::new();
    let copied_ok = wait_until(Duration::from_secs(4), || {
        copied = read_wl_paste(false).unwrap_or_default();
        copied.to_lowercase().contains("selectcopy")
    });
    assert!(
        copied_ok,
        "copied session text is on the clipboard, got {copied:?}"
    );
    paste_with_ctrl_shift_v(pid);
    let enter = Command::new("wtype")
        .args(["-k", "Return"])
        .status()
        .expect("send return");
    assert!(enter.success(), "send return after paste");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.matches("selectcopy").count() >= 2
    });
    assert!(
        shown,
        "pasted selection returns to the session view, got: {text}"
    );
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

#[test]
fn rebuilding_the_pane_keeps_the_session_output() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let app = open_printed_session(home, "KEEPME");
    let pid = app.child.id();
    click_named_button(pid, "Edit SSH config");
    wait_for_text(pid, "sshconfig");
    click_named_button(pid, "Cancel");
    let text = wait_for_text(pid, "keepme");
    assert!(
        text.contains("keepme"),
        "rebuilding the pane keeps the session output, got: {text}"
    );
}

fn scrolling_ssh(dir: &Path) -> String {
    write_ssh_standin(
        dir,
        "#!/bin/sh\nprintf 'EARLYMARK\\n'\ni=1\nwhile [ \"$i\" -le 300 ]; do\n  printf 'fill%s\\n' \"$i\"\n  i=$((i + 1))\ndone\nprintf 'KEEPMARK\\n'\ni=1\nwhile [ \"$i\" -le 1000 ]; do\n  printf 'more%s\\n' \"$i\"\n  i=$((i + 1))\ndone\nprintf 'LATEMARK\\n'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    )
}

#[test]
fn the_session_view_keeps_one_thousand_lines_of_scrollback() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = scrolling_ssh(&home.path().join("bin"));
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "latemark");
    focus_window(pid);
    thread::sleep(Duration::from_millis(200));
    let home_key = Command::new("wtype")
        .args(["-k", "Home"])
        .status()
        .expect("scroll the session view to the top");
    assert!(home_key.success(), "scroll the session view to the top");
    let mut text = String::new();
    let reached = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("keepmark")
    });
    assert!(
        reached,
        "the session view can scroll back to retained output, got: {text}"
    );
    assert!(
        !text.contains("earlymark"),
        "scrollback older than 1000 lines is gone, got: {text}"
    );
}

fn session_view_terminal_control(pid: u32) -> String {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def walk(node, depth, found):
    if node is None or depth > 24:
        return
    try:
        name = node.get_name() or ""
        role = (node.get_role_name() or "").lower()
    except Exception:
        return
    if "terminal" in role:
        found.append(f"{role}:{name}")
    try:
        count = node.get_child_count()
    except Exception:
        return
    for index in range(count):
        try:
            walk(node.get_child_at_index(index), depth + 1, found)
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
            walk(app, 0, found)
    except Exception:
        continue
print("\n".join(found))
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("read the session view control");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_session_view_is_a_terminal_control() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let app = open_printed_session(home, "TERMROLE");
    let pid = app.child.id();
    let mut found = String::new();
    let reached = wait_until(Duration::from_secs(8), || {
        found = session_view_terminal_control(pid);
        found.lines().any(|line| {
            let lower = line.to_lowercase();
            lower.contains("terminal") && lower.contains("session view")
        })
    });
    assert!(
        reached,
        "the session view is reachable as a terminal control, got: {found}"
    );
}

fn cwd_ssh(dir: &Path) -> String {
    write_ssh_standin(
        dir,
        "#!/bin/sh\nprintf '\\033]7;file://localhost/tmp/NSSCWD190\\007'\nprintf 'CWDSHOWN\\n'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    )
}

#[test]
fn the_session_view_shows_the_osc_7_working_directory() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = cwd_ssh(&home.path().join("bin"));
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "cwdshown");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("nsscwd190")
    });
    assert!(
        shown,
        "the session view shows the OSC 7 working directory, got: {text}"
    );
}

/// A session that writes every byte it receives to `log`, after it printed `start`.
fn open_raw_session(home: IsolatedHome, start: &str, log: &Path) -> RunningApp {
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = write_ssh_standin(
        &home.path().join("bin"),
        &format!(
            "#!/bin/sh\nstty raw -echo\nprintf '{start}RAWOPEN\\r\\n'\nexec cat > '{}'\n",
            log.display()
        ),
    );
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "rawopen");
    app
}

fn wait_for_bytes(log: &Path, wanted: &str) {
    let mut received = String::new();
    let arrived = wait_until(Duration::from_secs(6), || {
        received = fs::read(log)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        received.contains(wanted)
    });
    assert!(arrived, "the session receives {wanted:?}, got {received:?}");
}

#[test]
fn a_double_click_selects_a_word() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let app = open_printed_session(home, "FIRSTWORD SECONDWORD");
    let pid = app.child.id();
    float_window(pid);
    thread::sleep(Duration::from_millis(200));
    let (start_x, y, end_x, _) = word_box(pid, "SECONDWORD");
    set_primary("notselected");
    move_pointer((start_x + end_x) / 2, y);
    thread::sleep(Duration::from_millis(150));
    ydotool(&["click", "0xC0"]);
    ydotool(&["click", "0xC0"]);
    let mut selected = String::new();
    let word = wait_until(Duration::from_secs(4), || {
        selected = read_wl_paste(true).unwrap_or_default();
        selected == "SECONDWORD"
    });
    assert!(word, "a double click selects the word, got {selected:?}");
}

#[test]
fn the_mouse_wheel_scrolls_back_and_forth() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = scrolling_ssh(&home.path().join("bin"));
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "latemark");
    float_window(pid);
    thread::sleep(Duration::from_millis(200));
    point_at_session_view(pid);
    ydotool(&["mousemove", "--wheel", "-x", "0", "-y", "20"]);
    let scrolled = wait_until(Duration::from_secs(6), || {
        !visible_text(pid).contains("latemark")
    });
    assert!(scrolled, "the wheel scrolls back");
    ydotool(&["mousemove", "--wheel", "-x", "0", "-y", "-30"]);
    wait_for_text(pid, "latemark");
}

#[test]
fn a_program_that_asks_for_the_mouse_gets_clicks_and_the_wheel() {
    let _accessibility = AccessibilitySession::enable();
    let _clipboard = SavedClipboard::capture();
    let home = IsolatedHome::new();
    let log = home.path().join("session-in");
    let app = open_raw_session(home, "\\033[?1000h\\033[?1006h", &log);
    let pid = app.child.id();
    float_window(pid);
    thread::sleep(Duration::from_millis(200));
    set_primary("notpasted");
    point_at_session_view(pid);
    ydotool(&["click", "0xC0"]);
    wait_for_bytes(&log, "\u{1b}[<0;");
    middle_click_session_view();
    wait_for_bytes(&log, "\u{1b}[<1;");
    ydotool(&["mousemove", "--wheel", "-x", "0", "-y", "3"]);
    wait_for_bytes(&log, "\u{1b}[<64;");
    let received = fs::read_to_string(&log).expect("session input");
    assert!(!received.contains("notpasted"), "the program has the middle button");
}

#[test]
fn an_input_method_composes_and_enters_text() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let log = home.path().join("session-in");
    let app = open_raw_session(home, "", &log);
    let pid = app.child.id();
    focus_window(pid);
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/next-gui-tests/input_method.py");
    let mut input_method = Command::new("python3")
        .arg(script)
        .args(["COMPOSING", "日本語", "6"])
        .spawn()
        .expect("start the input method");
    wait_for_text(pid, "composing");
    assert_eq!(
        fs::read(&log).expect("session input"),
        b"",
        "the text is not sent while it is composed"
    );
    assert!(input_method.wait().expect("input method").success());
    wait_for_bytes(&log, "日本語");
    assert_eq!(fs::read_to_string(&log).expect("session input"), "日本語");
    let cleared = wait_until(Duration::from_secs(4), || {
        !visible_text(pid).contains("composing")
    });
    assert!(cleared, "the composed text is gone after it was entered");
}
