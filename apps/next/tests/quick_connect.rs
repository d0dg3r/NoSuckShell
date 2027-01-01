use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn capture_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let _ = fs::create_dir_all(&dir);
    dir
}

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
    let shot = capture_dir().join(format!("nosuckshell-next-quick-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = capture_dir().join(format!("nosuckshell-next-quick-{pid}-padded.png"));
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
    let readable = capture_dir().join(format!("nosuckshell-next-quick-{pid}-ocr.png"));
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

    fn ssh_dir(&self) -> PathBuf {
        self.path().join(".ssh")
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
    start_app_with_path(home, None)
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
    focus_window(pid);
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), name])
        .output()
        .expect("activate control");
    String::from_utf8_lossy(&output.stdout).contains("ACTIVATED")
}

fn open_quick_connect(pid: u32) {
    let opened = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Quick connect")
    });
    assert!(opened, "open quick connect");
}

fn accessibility_names(pid: u32) -> String {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()
names = []

def walk(node, depth):
    if node is None or depth > 24:
        return
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return
    if name:
        names.append(f"{role}:{name}")
    try:
        count = node.get_child_count()
    except Exception:
        return
    for index in range(count):
        try:
            walk(node.get_child_at_index(index), depth + 1)
        except Exception:
            continue

desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is None:
        continue
    try:
        if app.get_process_id() == pid:
            walk(app, 0)
    except Exception:
        continue
print("\n".join(names))
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("read accessibility names");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_first_open_of_quick_connect_uses_the_smart_form() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);

    open_quick_connect(pid);
    let mut names = String::new();
    let shown = wait_until(Duration::from_secs(6), || {
        names = accessibility_names(pid);
        names.contains("Smart form") && names.contains("Host") && names.contains("User")
    });
    assert!(
        shown,
        "the first open of quick connect uses the smart form, got: {names}"
    );
    assert!(
        names.contains("Start quick connect"),
        "the smart form can start a quick connect session, got: {names}"
    );
    assert!(
        !names.contains("Target command"),
        "the first open is not command mode, got: {names}"
    );
    assert!(
        !names.contains("Step 1 of 2"),
        "the first open is not the wizard, got: {names}"
    );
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

fn start_quick_session(pid: u32) {
    let started = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Start quick connect")
    });
    assert!(started, "start the quick connect session");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("port")
        .port()
}

fn generate_key(path: &Path) {
    let status = Command::new("ssh-keygen")
        .args(["-t", "ed25519", "-f", path.to_str().unwrap(), "-N", "", "-q"])
        .status()
        .expect("ssh-keygen");
    assert!(status.success(), "generate a throwaway key");
    let mut permissions = fs::metadata(path).expect("key metadata").permissions();
    permissions.set_mode(0o600);
    fs::set_permissions(path, permissions).expect("private key mode");
}

struct ThrowawaySshd {
    child: Child,
    port: u16,
    host_public: String,
}

impl ThrowawaySshd {
    fn start_in(home: &IsolatedHome, ssh_dir: &Path) -> Self {
        let dir = home.path().join("sshd");
        fs::create_dir_all(&dir).expect("sshd directory");
        let host_key = dir.join("host");
        let client_key = ssh_dir.join("id_test");
        generate_key(&host_key);
        generate_key(&client_key);
        fs::copy(
            format!("{}.pub", client_key.display()),
            dir.join("authorized_keys"),
        )
        .expect("authorized keys");
        let script = dir.join("session.sh");
        fs::write(
            &script,
            "#!/bin/sh\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
        )
        .expect("session script");
        let mut permissions = fs::metadata(&script).expect("script metadata").permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&script, permissions).expect("script mode");
        fs::write(dir.join("banner"), "unused\n").expect("banner");

        let port = free_port();
        let config = dir.join("sshd_config");
        fs::write(
            &config,
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\nBanner {}\nPermitTTY yes\nForceCommand {}\n",
                host_key.display(),
                dir.join("sshd.pid").display(),
                dir.join("authorized_keys").display(),
                dir.join("banner").display(),
                script.display(),
            ),
        )
        .expect("sshd config");

        let child = Command::new("/usr/bin/sshd")
            .args(["-f", config.to_str().unwrap(), "-D", "-e"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start throwaway sshd");
        let ready = wait_until(Duration::from_secs(4), || {
            TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        assert!(ready, "throwaway sshd is listening");
        let host_public = fs::read_to_string(format!("{}.pub", host_key.display()))
            .expect("host public key");
        Self {
            child,
            port,
            host_public,
        }
    }

    fn trust(&self, known_hosts: &Path, host: &str) {
        let key = self
            .host_public
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        let line = format!("[{host}]:{} {key}\n", self.port);
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(known_hosts)
            .expect("known_hosts");
        file.write_all(line.as_bytes()).expect("trust host key");
    }
}

impl Drop for ThrowawaySshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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

fn ssh_command_lines(pid: u32) -> Vec<String> {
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
        let stat = fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        let Some(after) = stat.rsplit_once(')') else {
            continue;
        };
        let mut fields = after.1.split_whitespace();
        let _state = fields.next();
        let ppid = fields.next().and_then(|value| value.parse::<u32>().ok());
        if ppid != Some(pid) && !is_descendant(pid, text.parse().unwrap_or(0)) {
            continue;
        }
        let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let rendered = cmdline
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        if rendered.contains("ssh") {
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

fn wait_for_visible(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains(needle)
    });
    assert!(seen, "session view shows {needle}, got: {text}");
    text
}

#[test]
fn quick_connect_starts_a_session_to_the_typed_address_and_leaves_the_ssh_config_unchanged() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    let original = "# keep this comment\nHost harbor\n  HostName old.example\n  User deploy\n";
    fs::write(chosen.join("config"), original).expect("ssh config");
    let sshd = ThrowawaySshd::start_in(&home, &chosen);
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    let identity = chosen.join("id_test");
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    fill_named_field(pid, "Host", &format!("127.0.0.1:{}", sshd.port));
    fill_named_field(pid, "User", &user);
    fill_named_field(pid, "Identity file", identity.to_str().unwrap());
    start_quick_session(pid);
    let text = wait_for_visible(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "quick connect opens a session to the typed address, got: {text}"
    );

    let mut commands = Vec::new();
    let saw_address = wait_until(Duration::from_secs(4), || {
        commands = ssh_command_lines(pid);
        commands.iter().any(|line| {
            line.contains("127.0.0.1")
                && line.split_whitespace().any(|arg| arg == "-p" || arg == &sshd.port.to_string())
                && !line.split_whitespace().any(|arg| arg == "harbor")
        })
    });
    assert!(
        saw_address,
        "quick connect starts system ssh with the typed address, got: {commands:?}"
    );
    let written = fs::read_to_string(chosen.join("config")).expect("ssh config after connect");
    assert_eq!(
        written, original,
        "quick connect leaves the SSH config unchanged"
    );
    assert!(
        !chosen.join("nosuckshell.metadata.json").exists(),
        "quick connect does not create host metadata"
    );
    let metadata = app
        .home
        .data_home()
        .join("NoSuckShell Next")
        .join("host-metadata.json");
    let metadata_text = fs::read_to_string(&metadata).unwrap_or_default();
    assert!(
        !metadata_text.contains("127.0.0.1"),
        "quick connect does not create host metadata, got: {metadata_text}"
    );
    let listed = accessibility_names(pid);
    assert!(
        !listed.lines().any(|line| line.starts_with("list item:") && line.contains("127.0.0.1")),
        "quick connect does not create a host, got: {listed}"
    );
}

fn ssh_started(pid: u32) -> bool {
    ssh_command_lines(pid)
        .iter()
        .any(|line| line.contains("ssh") && !line.contains("sshd"))
}

#[test]
fn a_missing_host_or_an_invalid_port_starts_nothing_and_shows_the_error() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let original = "Host harbor\n  User deploy\n";
    fs::write(home.ssh_dir().join("config"), original).expect("ssh config");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);

    open_quick_connect(pid);
    start_quick_session(pid);
    let mut names = String::new();
    let missing = wait_until(Duration::from_secs(6), || {
        names = accessibility_names(pid);
        names.contains("Host is required for quick connect.")
    });
    assert!(
        missing,
        "a missing host shows the error, got: {names}"
    );
    assert!(
        !ssh_started(pid),
        "a missing host starts no ssh process, got: {:?}",
        ssh_command_lines(pid)
    );

    fill_named_field(pid, "Host", "127.0.0.1:70000");
    start_quick_session(pid);
    let invalid = wait_until(Duration::from_secs(6), || {
        names = accessibility_names(pid);
        names.contains("Port must be an integer between 1 and 65535.")
    });
    assert!(
        invalid,
        "an invalid port shows the error, got: {names}"
    );
    assert!(
        !ssh_started(pid),
        "an invalid port starts no ssh process, got: {:?}",
        ssh_command_lines(pid)
    );
    let written = fs::read_to_string(app.home.ssh_dir().join("config")).expect("ssh config");
    assert_eq!(written, original, "a rejected quick connect leaves the SSH config unchanged");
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

fn start_named(pid: u32, name: &str) {
    let started = wait_until(Duration::from_secs(8), || activate_control(pid, name));
    assert!(started, "activate {name}");
}

fn wait_for_log(log: &Path) -> String {
    let mut argv = String::new();
    let seen = wait_until(Duration::from_secs(8), || {
        argv = fs::read_to_string(log).unwrap_or_default();
        !argv.trim().is_empty()
    });
    assert!(seen, "ssh stand-in recorded its arguments");
    argv
}

#[test]
fn wizard_smart_form_and_command_can_each_start_the_same_kind_of_session() {
    let _accessibility = AccessibilitySession::enable();
    for mode in ["Smart form", "Wizard", "Command"] {
        let home = IsolatedHome::new();
        let log = home.path().join("ssh-argv");
        let path = recording_ssh(&home.path().join("bin"), &log);
        let app = start_app_with_path(home, Some(&path));
        let pid = app.child.id();
        wait_for_window(pid);
        open_quick_connect(pid);
        if mode != "Smart form" {
            start_named(pid, mode);
        }
        if mode == "Command" {
            fill_named_field(pid, "Target command", "deploy@stand.example:2200");
        } else {
            fill_named_field(pid, "Host", "stand.example:2200");
            if mode == "Wizard" {
                start_named(pid, "Next");
                let user_step = wait_until(Duration::from_secs(6), || {
                    accessibility_names(pid).contains("Step 2 of 2")
                });
                assert!(user_step, "the wizard asks for the user after the host");
            }
            fill_named_field(pid, "User", "deploy");
        }
        start_quick_session(pid);
        wait_for_visible(pid, "remoteopen");
        let argv = wait_for_log(&log);
        assert!(
            argv.contains("deploy@stand.example") && argv.contains("-p 2200"),
            "{mode} starts the same kind of session, got: {argv}"
        );
        assert!(
            !argv.split_whitespace().any(|arg| arg == "harbor"),
            "{mode} does not pass a saved alias, got: {argv}"
        );
    }
}

#[test]
fn an_empty_user_uses_the_default_user_when_one_is_set() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let data = home.data_home().join("NoSuckShell Next");
    fs::create_dir_all(&data).expect("next data directory");
    fs::write(data.join("host-metadata.json"), "{\"defaultUser\":\"casey\"}")
        .expect("default user");
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    fill_named_field(pid, "Host", "stand.example");
    fill_named_field(pid, "casey", "");
    start_quick_session(pid);
    wait_for_visible(pid, "remoteopen");
    let argv = wait_for_log(&log);
    assert!(
        argv.contains("casey@stand.example"),
        "an empty user uses the default user, got: {argv}"
    );
}

#[test]
fn a_jump_wins_over_proxy_command_and_optional_fields_are_passed() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let identity = home.ssh_dir().join("id_quick");
    generate_key(&identity);
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);
    let identity_text = identity.display().to_string();
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    fill_named_field(pid, "Host", "stand.example");
    fill_named_field(pid, "User", "deploy");
    fill_named_field(pid, "Identity file", &identity_text);
    fill_named_field(pid, "Proxy jump", "jump.example");
    fill_named_field(pid, "Proxy command", "corkscrew proxy 22");
    start_quick_session(pid);
    wait_for_visible(pid, "remoteopen");
    let argv = wait_for_log(&log);
    assert!(
        argv.contains(&format!("-i {identity_text}")),
        "a set identity file is passed, got: {argv}"
    );
    assert!(
        argv.contains("-J jump.example"),
        "a set jump is passed, got: {argv}"
    );
    assert!(
        !argv.contains("ProxyCommand="),
        "a jump wins over ProxyCommand, got: {argv}"
    );
}

#[test]
fn bracketed_ipv6_with_a_port_sets_the_port() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    fill_named_field(pid, "Host", "[2001:db8::1]:2200");
    fill_named_field(pid, "User", "deploy");
    start_quick_session(pid);
    wait_for_visible(pid, "remoteopen");
    let argv = wait_for_log(&log);
    assert!(
        argv.contains("deploy@2001:db8::1") && argv.contains("-p 2200"),
        "bracketed IPv6 with a port sets the port, got: {argv}"
    );
}

#[test]
fn a_typed_address_that_matches_a_saved_host_stays_its_own_session() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    fs::write(
        home.ssh_dir().join("config"),
        "Host harbor\n  HostName stand.example\n  User deploy\n",
    )
    .expect("ssh config");
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);
    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    fill_named_field(pid, "Host", "stand.example");
    fill_named_field(pid, "User", "deploy");
    start_quick_session(pid);
    wait_for_visible(pid, "remoteopen");
    let argv = wait_for_log(&log);
    assert!(
        argv.contains("deploy@stand.example"),
        "quick connect uses the typed address, got: {argv}"
    );
    assert!(
        !argv.split_whitespace().any(|arg| arg == "harbor"),
        "a matching saved host does not turn quick connect into that alias, got: {argv}"
    );
    let metadata = app
        .home
        .data_home()
        .join("NoSuckShell Next")
        .join("host-metadata.json");
    let metadata_text = fs::read_to_string(&metadata).unwrap_or_default();
    let recorded = serde_json::from_str::<serde_json::Value>(&metadata_text)
        .ok()
        .and_then(|value| {
            value
                .get("hosts")
                .and_then(|hosts| hosts.get("harbor"))
                .and_then(|host| host.get("lastUsedAt"))
                .cloned()
        });
    assert!(
        recorded.is_none() || recorded == Some(serde_json::Value::Null),
        "quick connect does not record last use for a matching saved host, got: {metadata_text}"
    );
}

#[test]
fn auto_trust_off_asks_and_on_accepts_a_new_key_while_a_changed_key_fails() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    fs::write(chosen.join("config"), "# no saved host\n").expect("ssh config");
    let sshd = ThrowawaySshd::start_in(&home, &chosen);
    let identity = chosen.join("id_test");
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());
    let host = format!("127.0.0.1:{}", sshd.port);

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    let names = accessibility_names(pid);
    assert!(
        names.contains("Auto-trust off"),
        "auto-trust is off by default, got: {names}"
    );
    fill_named_field(pid, "Host", &host);
    fill_named_field(pid, "User", &user);
    fill_named_field(pid, "Identity file", identity.to_str().unwrap());
    start_quick_session(pid);
    let prompt = wait_for_visible(pid, "sha256");
    assert!(
        prompt.contains("sha256"),
        "with auto-trust off, a new host key asks, got: {prompt}"
    );
    let trusted = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Trust host")
    });
    assert!(trusted, "Trust host stays available when auto-trust is off");
    let opened = wait_until(Duration::from_secs(12), || {
        visible_text(pid).contains("emoteopen")
            || accessibility_names(pid).contains("Quick: ")
    });
    assert!(
        opened,
        "Trust host confirms the question and the session continues, got: {}",
        visible_text(pid)
    );
}

#[test]
fn auto_trust_on_accepts_a_new_key_without_trust_host() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    fs::write(chosen.join("config"), "# no saved host\n").expect("ssh config");
    let sshd = ThrowawaySshd::start_in(&home, &chosen);
    let identity = chosen.join("id_test");
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    start_named(pid, "Auto-trust off");
    let on = wait_until(Duration::from_secs(6), || {
        accessibility_names(pid).contains("Auto-trust on")
    });
    assert!(on, "auto-trust can be switched on");
    fill_named_field(pid, "Host", &format!("127.0.0.1:{}", sshd.port));
    fill_named_field(pid, "User", &user);
    fill_named_field(pid, "Identity file", identity.to_str().unwrap());
    start_quick_session(pid);
    let opened = wait_until(Duration::from_secs(12), || {
        visible_text(pid).contains("emoteopen")
            || accessibility_names(pid).contains("Quick: ")
    });
    assert!(
        opened,
        "with auto-trust on, a new key is accepted, got: {}",
        visible_text(pid)
    );
    assert!(
        !activate_control(pid, "Trust host"),
        "auto-trust on does not ask for Trust host"
    );
    let known = fs::read_to_string(chosen.join("known_hosts")).unwrap_or_default();
    assert!(
        known.contains("ssh-") || known.contains("ecdsa"),
        "auto-trust on records the new key, got: {known}"
    );
}

#[test]
fn a_changed_quick_connect_host_key_stays_an_error() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    fs::write(chosen.join("config"), "# no saved host\n").expect("ssh config");
    let sshd = ThrowawaySshd::start_in(&home, &chosen);
    let other = home.path().join("other-host");
    generate_key(&other);
    let public = fs::read_to_string(format!("{}.pub", other.display())).expect("other public key");
    let key = public
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    fs::write(
        chosen.join("known_hosts"),
        format!("[127.0.0.1]:{} {key}\n", sshd.port),
    )
    .expect("changed known_hosts");
    let identity = chosen.join("id_test");
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    open_quick_connect(pid);
    start_named(pid, "Auto-trust off");
    fill_named_field(pid, "Host", &format!("127.0.0.1:{}", sshd.port));
    fill_named_field(pid, "User", &user);
    fill_named_field(pid, "Identity file", identity.to_str().unwrap());
    start_quick_session(pid);
    let text = wait_for_visible(pid, "hostkeyhaschanged");
    assert!(
        text.contains("hostkeyhaschanged"),
        "a changed key stays an error, got: {text}"
    );
    let later = visible_text(pid);
    assert!(
        !later.contains("emoteopen"),
        "a changed key does not open the session, got: {later}"
    );
}
