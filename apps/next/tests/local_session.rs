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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-local-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-local-{pid}-padded.png"));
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
    let readable = std::env::temp_dir().join(format!("nosuckshell-next-local-{pid}-ocr.png"));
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

fn start_app(home: IsolatedHome) -> RunningApp {
    start_app_with(home, None, None)
}

fn start_app_with(
    home: IsolatedHome,
    path: Option<&str>,
    shell: Option<Option<&str>>,
) -> RunningApp {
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
    match shell {
        Some(Some(shell)) => {
            command.env("SHELL", shell);
        }
        Some(None) => {
            command.env_remove("SHELL");
        }
        None => {}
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

fn wait_for_text(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains(needle)
    });
    assert!(seen, "session view shows {needle}, got: {text}");
    text
}

fn child_command_lines(pid: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let proc = Path::new("/proc");
    let Ok(entries) = fs::read_dir(proc) else {
        return lines;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(text) = name.to_str() else {
            continue;
        };
        if !text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let child_pid: u32 = text.parse().unwrap_or(0);
        if child_pid == pid || !is_descendant(pid, child_pid) {
            continue;
        }
        let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let rendered = cmdline
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        if !rendered.is_empty() {
            lines.push(rendered);
        }
    }
    lines
}

fn is_descendant(ancestor: u32, mut pid: u32) -> bool {
    for _ in 0..8 {
        if pid == 0 || pid == 1 {
            return false;
        }
        if pid == ancestor {
            return true;
        }
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let Some(after) = stat.rsplit_once(')') else {
            return false;
        };
        let mut fields = after.1.split_whitespace();
        let _state = fields.next();
        let Some(ppid) = fields.next().and_then(|value| value.parse::<u32>().ok()) else {
            return false;
        };
        if ppid == ancestor {
            return true;
        }
        pid = ppid;
    }
    false
}

#[test]
fn starting_a_local_session_opens_a_local_shell_and_shows_its_output() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);

    let mut commands = Vec::new();
    let saw_shell = wait_until(Duration::from_secs(8), || {
        commands = child_command_lines(pid);
        commands.iter().any(|line| {
            let program = line.split_whitespace().next().unwrap_or("");
            let name = Path::new(program)
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or(program);
            matches!(name, "zsh" | "bash" | "sh" | "fish" | "dash")
                || name.ends_with("zsh")
                || name.ends_with("bash")
        })
    });
    assert!(
        saw_shell,
        "starting a local session opens a local shell, got: {commands:?}"
    );

    type_session_line(pid, "printf 'LOCALOPEN\\n'");
    let text = wait_for_text(pid, "localopen");
    assert!(
        text.contains("localopen"),
        "the session view shows the local shell output, got: {text}"
    );
}

fn write_login_shell_standin(path: &Path, log: &Path) {
    fs::write(
        path,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\nprintf 'LOGINSHELL\\n'\nwhile IFS= read -r line; do\n  printf 'LOCALGOT:%s\\n' \"$line\"\ndone\n",
            log.display()
        ),
    )
    .expect("login shell stand-in");
    let mut permissions = fs::metadata(path).expect("stand-in metadata").permissions();
    use std::os::unix::fs::PermissionsExt;
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions).expect("stand-in mode");
}

#[test]
fn with_no_shell_chosen_the_login_shell_starts() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let standin = home.path().join("login-shell");
    let log = home.path().join("login-shell-argv");
    write_login_shell_standin(&standin, &log);

    let app = start_app_with(home, None, Some(Some(standin.to_str().unwrap())));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);
    let text = wait_for_text(pid, "loginshell");
    assert!(
        text.contains("loginshell"),
        "with no shell chosen, the login shell starts, got: {text}"
    );

    let argv = fs::read_to_string(&log).expect("recorded login shell arguments");
    assert!(
        argv.split_whitespace().any(|arg| arg == "-l"),
        "the login shell starts as a login shell, got: {argv}"
    );

    let mut commands = Vec::new();
    let saw_standin = wait_until(Duration::from_secs(4), || {
        commands = child_command_lines(pid);
        commands
            .iter()
            .any(|line| line.contains(standin.to_str().unwrap()))
    });
    assert!(
        saw_standin,
        "the started local shell is the login shell, got: {commands:?}"
    );
}

#[test]
fn a_local_shell_that_does_not_start_keeps_the_window_and_shows_the_error() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let missing = home.path().join("missing-local-shell");
    let app = start_app_with(home, None, Some(Some(missing.to_str().unwrap())));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);

    let text = wait_for_text(pid, "localshell");
    assert!(
        text.contains("localshell"),
        "a local shell that does not start shows the error, got: {text}"
    );
    let window = wait_for_window(pid);
    assert_eq!(
        window.get("title").and_then(|value| value.as_str()),
        Some("NoSuckShell Next"),
        "the window stays open when the local shell does not start"
    );
    let later = visible_text(pid);
    assert!(
        !later.contains("loginshell") && !later.contains("localopen"),
        "the pane stays empty when the local shell does not start, got: {later}"
    );
    let commands = child_command_lines(pid);
    assert!(
        !commands
            .iter()
            .any(|line| line.contains(missing.to_str().unwrap())),
        "a local shell that does not start leaves no shell process, got: {commands:?}"
    );
}

fn account_login_shell() -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());
    let output = Command::new("getent")
        .args(["passwd", &user])
        .output()
        .expect("read the account login shell");
    let line = String::from_utf8_lossy(&output.stdout);
    line.trim()
        .rsplit(':')
        .next()
        .expect("account login shell")
        .to_string()
}

#[test]
fn with_no_shell_environment_the_account_login_shell_starts() {
    let _accessibility = AccessibilitySession::enable();
    let login_shell = account_login_shell();
    let home = IsolatedHome::new();
    let app = start_app_with(home, None, Some(None));
    let pid = app.child.id();
    wait_for_window(pid);
    start_local_session(pid);

    let mut commands = Vec::new();
    let saw_login_shell = wait_until(Duration::from_secs(8), || {
        commands = child_command_lines(pid);
        commands.iter().any(|line| {
            line.split_whitespace().next() == Some(login_shell.as_str())
                || line.contains(&login_shell)
        })
    });
    assert!(
        saw_login_shell,
        "with no shell chosen, the account login shell starts, expected {login_shell}, got: {commands:?}"
    );
}
