use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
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
    if !opened {
        let alive = Path::new(&format!("/proc/{pid}")).exists();
        let clients = hyprland_clients()
            .into_iter()
            .map(|client| {
                format!(
                    "{}:{}",
                    client.get("pid").and_then(|v| v.as_u64()).unwrap_or(0),
                    client.get("title").and_then(|v| v.as_str()).unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let stderr = fs::read_to_string("/tmp/nss-193-app.err").unwrap_or_default();
        panic!("NoSuckShell Next window is open, pid {pid} alive {alive}, clients {clients}, stderr {stderr}");
    }
    found.expect("window")
}

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-split-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-split-{pid}-padded.png"));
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
    let readable = std::env::temp_dir().join(format!("nosuckshell-next-split-{pid}-ocr.png"));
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
    // A floating window can cover the tiled test window, so a click lands on the overlay.
    let floated = window.get("floating").and_then(|v| v.as_bool()) == Some(true);
    if !floated {
        let float = Command::new("hyprctl")
            .args(["dispatch", "hl.dsp.window.float({ action = 'enable' })"])
            .status()
            .expect("float window");
        assert!(float.success(), "float the NoSuckShell Next window");
        let moved = Command::new("hyprctl")
            .args(["dispatch", "hl.dsp.window.move({ x = 40, y = 40 })"])
            .status()
            .expect("move window");
        assert!(moved.success(), "move the NoSuckShell Next window");
        let resized = Command::new("hyprctl")
            .args(["dispatch", "hl.dsp.window.resize({ x = 1400, y = 900 })"])
            .status()
            .expect("resize window");
        assert!(resized.success(), "resize the NoSuckShell Next window");
        let ready = wait_until(Duration::from_secs(4), || {
            window_for_pid(pid)
                .and_then(|client| {
                    let floating = client.get("floating").and_then(|v| v.as_bool())?;
                    let size = client.get("size")?.as_array()?;
                    Some(floating && size[0].as_i64()? == 1400 && size[1].as_i64()? == 900)
                })
                .unwrap_or(false)
        });
        assert!(ready, "the NoSuckShell Next window is floated for clicks");
        thread::sleep(Duration::from_millis(200));
    }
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
    let child = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"))
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .env_remove("SSH_AUTH_SOCK")
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start nosuckshell-next");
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
    activate_host_action(pid, "", name)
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
    if not alias and name == wanted and role == "button":
        return click(node)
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
    fn start_in(home: &IsolatedHome, ssh_dir: &Path, banner: &str) -> Self {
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
            "#!/bin/sh\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  case \"$line\" in\n    exit) exit 0 ;;\n    size) printf 'SIZE:%s\\n' \"$(stty size)\" ;;\n    *) printf 'SESSIONGOT:%s\\n' \"$line\" ;;\n  esac\ndone\n",
        )
        .expect("session script");
        let mut permissions = fs::metadata(&script).expect("script metadata").permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&script, permissions).expect("script mode");
        fs::write(dir.join("banner"), format!("{banner}\n")).expect("banner");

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

fn write_saved_hosts(ssh_dir: &Path, aliases: &[&str], port: u16) {
    let user = std::env::var("USER").unwrap_or_else(|_| "joe".to_string());
    let identity = ssh_dir.join("id_test").display().to_string();
    let mut config = String::new();
    for alias in aliases {
        config.push_str(&format!(
            "Host {alias}\n  HostName 127.0.0.1\n  Port {port}\n  User {user}\n  IdentityFile {identity}\n  IdentitiesOnly yes\n"
        ));
    }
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

fn ssh_sessions_for(pid: u32, alias: &str) -> usize {
    ssh_command_lines(pid)
        .iter()
        .filter(|line| line.split_whitespace().any(|arg| arg == alias))
        .count()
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

fn prepare_hosts(home: &IsolatedHome, aliases: &[&str]) -> (PathBuf, ThrowawaySshd) {
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(home, &chosen);
    let sshd = ThrowawaySshd::start_in(home, &chosen, "unused");
    write_saved_hosts(&chosen, aliases, sshd.port);
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    for alias in aliases {
        sshd.trust(&chosen.join("known_hosts"), alias);
    }
    (chosen, sshd)
}

fn split_focused_session(pid: u32) {
    focus_window(pid);
    let split = wait_until(Duration::from_secs(8), || activate_control(pid, "Split"));
    assert!(split, "Split is offered for the session");
}

fn window_origin(pid: u32) -> (i32, i32) {
    let window = wait_for_window(pid);
    let at = window.get("at").and_then(|v| v.as_array()).expect("window position");
    (
        at[0].as_i64().expect("window x") as i32,
        at[1].as_i64().expect("window y") as i32,
    )
}

fn control_center(pid: u32, role: &str, name: &str) -> Option<(i32, i32)> {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
role_wanted = sys.argv[2]
name_wanted = sys.argv[3]
Atspi.init()

def walk(node, depth):
    if node is None or depth > 24:
        return None
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return None
    if role == role_wanted and (name == name_wanted or name.startswith(name_wanted)):
        try:
            extents = node.get_extents(Atspi.CoordType.WINDOW)
            if extents.width > 0 and extents.height > 0:
                return (extents.x + extents.width // 2, extents.y + extents.height // 2)
        except Exception:
            return None
    try:
        count = node.get_child_count()
    except Exception:
        return None
    for index in range(count):
        try:
            found = walk(node.get_child_at_index(index), depth + 1)
        except Exception:
            found = None
        if found is not None:
            return found
    return None

desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is None:
        continue
    try:
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        found = walk(app, 0)
        if found is not None:
            print(f"{found[0]} {found[1]}")
            sys.exit(0)
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), role, name])
        .output()
        .expect("locate control");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split_whitespace();
    let x = parts.next()?.parse::<i32>().ok()?;
    let y = parts.next()?.parse::<i32>().ok()?;
    let (ox, oy) = window_origin(pid);
    Some((ox + x, oy + y))
}

fn pointer_scale() -> i32 {
    static SCALE: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *SCALE.get_or_init(|| {
        // Absolute ydotool positions are doubled on this Wayland seat.
        ydotool(&["mousemove", "-a", "-x", "200", "-y", "200"]);
        thread::sleep(Duration::from_millis(40));
        let output = Command::new("hyprctl")
            .arg("cursorpos")
            .output()
            .expect("cursor position");
        let text = String::from_utf8_lossy(&output.stdout);
        let x = text
            .split(',')
            .next()
            .and_then(|value| value.trim().parse::<i32>().ok())
            .unwrap_or(400);
        (x / 200).max(1)
    })
}

fn move_pointer_for_drag(x: i32, y: i32) {
    let scale = pointer_scale();
    ydotool(&[
        "mousemove",
        "-a",
        "-x",
        &(x / scale).to_string(),
        "-y",
        &(y / scale).to_string(),
    ]);
}

fn ydotool(args: &[&str]) {
    let status = Command::new("ydotool")
        .env("YDOTOOL_SOCKET", "/run/user/1000/.ydotool_socket")
        .args(args)
        .status()
        .expect("ydotool");
    assert!(status.success(), "ydotool {}", args.join(" "));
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

fn click_at(x: i32, y: i32) {
    move_pointer(x, y);
    thread::sleep(Duration::from_millis(80));
    ydotool(&["click", "0xC0"]);
}

fn drag_to(from: (i32, i32), to: (i32, i32)) {
    let _ = pointer_scale();
    move_pointer(from.0, from.1);
    thread::sleep(Duration::from_millis(80));
    ydotool(&["click", "0x40"]);
    thread::sleep(Duration::from_millis(80));
    let steps = 12;
    for step in 1..=steps {
        let x = from.0 + (to.0 - from.0) * step / steps;
        let y = from.1 + (to.1 - from.1) * step / steps;
        move_pointer_for_drag(x, y);
        thread::sleep(Duration::from_millis(40));
    }
    thread::sleep(Duration::from_millis(80));
    ydotool(&["click", "0x80"]);
}

fn split_with_alt(pid: u32) {
    focus_window(pid);
    let mut center = None;
    let found = wait_until(Duration::from_secs(8), || {
        center = control_center(pid, "button", "Split");
        center.is_some()
    });
    assert!(found, "Split is offered for the session");
    let (x, y) = center.expect("Split position");
    ydotool(&["key", "56:1"]);
    thread::sleep(Duration::from_millis(80));
    click_at(x, y);
    thread::sleep(Duration::from_millis(80));
    ydotool(&["key", "56:0"]);
}

fn control_centers(pid: u32, role: &str, name: &str) -> Vec<(i32, i32)> {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
role_wanted = sys.argv[2]
name_wanted = sys.argv[3]
Atspi.init()

def walk(node, depth):
    if node is None or depth > 24:
        return
    try:
        name = node.get_name() or ""
        role = node.get_role_name() or ""
    except Exception:
        return
    if role == role_wanted and (name == name_wanted or name.startswith(name_wanted)):
        try:
            extents = node.get_extents(Atspi.CoordType.WINDOW)
            if extents.width > 0 and extents.height > 0:
                print(f"{extents.x + extents.width // 2} {extents.y + extents.height // 2}")
        except Exception:
            pass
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
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        walk(app, 0)
        sys.exit(0)
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), role, name])
        .output()
        .expect("locate controls");
    let (ox, oy) = window_origin(pid);
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let x = parts.next()?.parse::<i32>().ok()?;
            let y = parts.next()?.parse::<i32>().ok()?;
            Some((ox + x, oy + y))
        })
        .collect()
}

fn large_named_count(pid: u32, name: &str) -> usize {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
name_wanted = sys.argv[2]
Atspi.init()
count = 0

def walk(node, depth):
    global count
    if node is None or depth > 24:
        return
    try:
        name = node.get_name() or ""
    except Exception:
        return
    if name == name_wanted:
        try:
            extents = node.get_extents(Atspi.CoordType.WINDOW)
            if extents.width >= 180 and extents.height >= 120:
                count += 1
        except Exception:
            pass
    try:
        children = node.get_child_count()
    except Exception:
        return
    for index in range(children):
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
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        walk(app, 0)
        print(count)
        sys.exit(0)
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), name])
        .output()
        .expect("count named views");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

fn largest_named_bounds(pid: u32, name: &str) -> Option<(i32, i32, i32, i32)> {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
name_wanted = sys.argv[2]
Atspi.init()
best = None

def walk(node, depth):
    global best
    if node is None or depth > 24:
        return
    try:
        name = node.get_name() or ""
    except Exception:
        return
    if name == name_wanted:
        try:
            role = node.get_role_name() or ""
            extents = node.get_extents(Atspi.CoordType.WINDOW)
            area = extents.width * extents.height
            # The terminal reports the visible session. A parent pane can report a taller box.
            rank = 2 if role == "terminal" else 1
            if area > 0 and (best is None or rank > best[5] or (rank == best[5] and area > best[4])):
                best = (extents.x, extents.y, extents.width, extents.height, area, rank)
        except Exception:
            pass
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
        app_pid = app.get_process_id()
    except Exception:
        continue
    if app_pid == pid:
        walk(app, 0)
        if best is not None:
            print(f"{best[0]} {best[1]} {best[2]} {best[3]}")
            sys.exit(0)
sys.exit(1)
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string(), name])
        .output()
        .expect("locate named bounds");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split_whitespace();
    let x = parts.next()?.parse::<i32>().ok()?;
    let y = parts.next()?.parse::<i32>().ok()?;
    let width = parts.next()?.parse::<i32>().ok()?;
    let height = parts.next()?.parse::<i32>().ok()?;
    let (ox, oy) = window_origin(pid);
    Some((ox + x, oy + y, width, height))
}

fn empty_pane_body(pid: u32) -> Option<(i32, i32)> {
    let mut points = control_centers(pid, "label", "Empty pane");
    points.sort_by_key(|point| point.1);
    points.pop()
}

fn drop_host_on_empty_pane(pid: u32, alias: &str) {
    focus_window(pid);
    let mut from = None;
    let mut to = None;
    let found = wait_until(Duration::from_secs(8), || {
        from = control_center(pid, "list item", alias);
        to = empty_pane_body(pid);
        from.is_some() && to.is_some()
    });
    assert!(found, "host {alias} and an empty pane are both visible");
    drag_to(from.expect("host"), to.expect("empty pane"));
}

#[test]
fn splitting_a_session_opens_its_own_session_in_the_new_pane() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor"]);
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    split_focused_session(pid);

    let mut sessions = 0;
    let opened = wait_until(Duration::from_secs(8), || {
        sessions = ssh_sessions_for(pid, "harbor");
        sessions >= 2
    });
    assert!(
        opened,
        "splitting a session opens its own session in the new pane, got {sessions} ssh processes"
    );
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "the new pane shows its session, got: {text}"
    );
}

#[test]
fn alt_split_creates_an_empty_pane_and_a_dropped_host_opens_there() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor", "quay"]);
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    split_with_alt(pid);

    let mut harbor_sessions = 0;
    let mut seen = String::new();
    let stayed = wait_until(Duration::from_secs(4), || {
        harbor_sessions = ssh_sessions_for(pid, "harbor");
        seen = visible_text(pid);
        harbor_sessions == 1 && seen.contains("emptypane")
    });
    assert!(
        stayed,
        "Alt during a split creates an empty pane and leaves the session in place, harbor sessions {harbor_sessions}, text {seen}"
    );

    drop_host_on_empty_pane(pid, "quay");
    let mut quay_sessions = 0;
    let opened = wait_until(Duration::from_secs(8), || {
        quay_sessions = ssh_sessions_for(pid, "quay");
        quay_sessions >= 1
    });
    assert!(
        opened,
        "a host dropped on the empty pane opens there, got {quay_sessions} quay sessions"
    );
    let text = wait_for_text(pid, "quay");
    assert!(
        text.contains("quay"),
        "the dropped host is shown in the pane, got: {text}"
    );
}

#[test]
fn dropping_a_host_on_an_edge_splits_the_pane() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor", "quay"]);
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    focus_window(pid);

    let mut pane = None;
    let mut host = None;
    let found = wait_until(Duration::from_secs(8), || {
        pane = largest_named_bounds(pid, "Session view");
        host = control_center(pid, "list item", "quay");
        pane.is_some() && host.is_some()
    });
    assert!(found, "the session pane and host quay are visible");
    let (x, y, width, height) = pane.expect("session pane");
    let edge = (x + width - 16, y + height / 2);
    drag_to(host.expect("quay"), edge);

    let mut harbor_sessions = 0;
    let mut quay_sessions = 0;
    let split = wait_until(Duration::from_secs(8), || {
        harbor_sessions = ssh_sessions_for(pid, "harbor");
        quay_sessions = ssh_sessions_for(pid, "quay");
        harbor_sessions >= 1 && quay_sessions >= 1
    });
    assert!(
        split,
        "a drop on an edge splits the pane, harbor sessions {harbor_sessions}, quay sessions {quay_sessions}"
    );
    let text = wait_for_text(pid, "quay");
    assert!(
        text.contains("harbor") && text.contains("quay"),
        "both hosts stay visible after an edge drop, got: {text}"
    );
}

#[test]
fn dropping_a_host_in_the_center_replaces_the_view() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor", "quay"]);
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    focus_window(pid);

    let mut pane = None;
    let mut host = None;
    let mut views_before = 0;
    let found = wait_until(Duration::from_secs(8), || {
        pane = largest_named_bounds(pid, "Session view");
        host = control_center(pid, "list item", "quay");
        views_before = large_named_count(pid, "Session view");
        pane.is_some() && host.is_some() && views_before > 0
    });
    assert!(found, "the session pane and host quay are visible");
    let (x, y, width, height) = pane.expect("session pane");
    let center = (x + width / 2, y + height / 2);
    drag_to(host.expect("quay"), center);

    let mut harbor_sessions = 0;
    let mut quay_sessions = 0;
    let mut views = 0;
    let replaced = wait_until(Duration::from_secs(8), || {
        harbor_sessions = ssh_sessions_for(pid, "harbor");
        quay_sessions = ssh_sessions_for(pid, "quay");
        views = large_named_count(pid, "Session view");
        quay_sessions >= 1 && harbor_sessions == 0 && views == views_before
    });
    assert!(
        replaced,
        "a drop in the center replaces the view, harbor sessions {harbor_sessions}, quay sessions {quay_sessions}, session views {views}"
    );
}

#[test]
fn closing_a_session_leaves_the_pane_empty() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor"]);
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    focus_window(pid);

    let closed = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Close session")
    });
    assert!(closed, "Close session is offered for the open session");

    let mut sessions = 1;
    let mut seen = String::new();
    let emptied = wait_until(Duration::from_secs(8), || {
        sessions = ssh_sessions_for(pid, "harbor");
        seen = visible_text(pid);
        sessions == 0 && seen.contains("emptypane")
    });
    assert!(
        emptied,
        "closing a session leaves the pane empty, harbor sessions {sessions}, text {seen}"
    );
}

/// Window areas of the visible session views, from the top left.
fn session_areas(pid: u32) -> Vec<(i32, i32, i32, i32)> {
    let script = r#"
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

pid = int(sys.argv[1])
Atspi.init()

def walk(node, depth):
    if node is None or depth > 32:
        return
    try:
        if node.get_name() == "Session view" and node.get_role_name() == "terminal":
            area = node.get_extents(Atspi.CoordType.WINDOW)
            print(area.x, area.y, area.width, area.height)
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
    try:
        if app is not None and app.get_process_id() == pid:
            walk(app, 0)
    except Exception:
        continue
"#;
    let output = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .output()
        .expect("locate session views");
    let mut areas: Vec<_> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace().map(|part| part.parse::<i32>().ok());
            Some((parts.next()??, parts.next()??, parts.next()??, parts.next()??))
        })
        .collect();
    areas.sort();
    areas
}

fn wait_for_sessions(pid: u32, count: usize) -> Vec<(i32, i32, i32, i32)> {
    let mut areas = Vec::new();
    let found = wait_until(Duration::from_secs(10), || {
        areas = session_areas(pid);
        areas.len() == count
    });
    assert!(found, "{count} session views are visible, got: {areas:?}");
    areas
}

fn start_harbor() -> (RunningApp, ThrowawaySshd, u32) {
    let home = IsolatedHome::new();
    let (_chosen, sshd) = prepare_hosts(&home, &["harbor"]);
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    (app, sshd, pid)
}

/// Rows and columns of each session, oldest first. The terminal of its ssh client has them.
fn session_sizes(pid: u32) -> Vec<(u32, u32)> {
    let mut clients: Vec<u32> = fs::read_dir("/proc")
        .expect("processes")
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|process| {
            fs::read_to_string(format!("/proc/{process}/comm")).is_ok_and(|name| name.trim() == "ssh")
                && is_descendant(pid, *process)
        })
        .collect();
    clients.sort();
    clients
        .into_iter()
        .filter_map(|process| {
            let output = Command::new("stty")
                .args(["-F", &format!("/proc/{process}/fd/0"), "size"])
                .output()
                .ok()?;
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            let (rows, columns) = text.trim().split_once(' ')?;
            Some((rows.parse().ok()?, columns.parse().ok()?))
        })
        .collect()
}

/// Drag the divider of a 1400 pixel wide window from one share of the left pane to another.
fn drag_divider(pid: u32, from: f32, to: f32) {
    let (ox, oy) = window_origin(pid);
    let position = |share: f32| ox + 342 + (1056. * share) as i32;
    drag_to((position(from), oy + 450), (position(to), oy + 450));
}

fn wait_for_share(pid: u32, wanted: f32) {
    let mut sizes = Vec::new();
    let reached = wait_until(Duration::from_secs(6), || {
        sizes = session_sizes(pid);
        sizes.len() == 2 && {
            let share = sizes[0].1 as f32 / (sizes[0].1 + sizes[1].1) as f32;
            (share - wanted).abs() < 0.03
        }
    });
    assert!(reached, "the left pane has a share of {wanted}, got sizes {sizes:?}");
}

#[test]
fn closing_a_pane_removes_it_and_the_last_pane_stays() {
    let _accessibility = AccessibilitySession::enable();
    let (_app, _sshd, pid) = start_harbor();
    split_focused_session(pid);
    wait_for_sessions(pid, 2);

    assert!(activate_control(pid, "Close pane"), "close a pane");
    wait_for_sessions(pid, 1);
    let ended = wait_until(Duration::from_secs(8), || {
        ssh_sessions_for(pid, "harbor") == 1
    });
    assert!(ended, "closing a pane ends only its session");

    assert!(activate_control(pid, "Close pane"), "close the last pane");
    wait_for_sessions(pid, 0);
    wait_for_text(pid, "emptypane");
    let ended = wait_until(Duration::from_secs(8), || {
        ssh_sessions_for(pid, "harbor") == 0
    });
    assert!(ended, "closing the last pane ends its session");

    start_saved_host(pid, "harbor");
    wait_for_sessions(pid, 1);
}

#[test]
fn a_divider_can_be_dragged_between_the_limits() {
    let _accessibility = AccessibilitySession::enable();
    let (_app, _sshd, pid) = start_harbor();
    split_focused_session(pid);
    wait_for_sessions(pid, 2);
    wait_for_share(pid, 0.6);

    drag_divider(pid, 0.6, 0.4);
    wait_for_share(pid, 0.4);
    drag_divider(pid, 0.4, 0.05);
    wait_for_share(pid, 0.2);
    drag_divider(pid, 0.2, 0.95);
    wait_for_share(pid, 0.8);
}

#[test]
fn another_ratio_can_be_chosen_for_a_new_split() {
    let _accessibility = AccessibilitySession::enable();
    let (_app, _sshd, pid) = start_harbor();
    assert!(activate_control(pid, "New split 60/40"), "choose 70/30");
    let offered = wait_until(Duration::from_secs(4), || {
        control_center(pid, "button", "New split 70/30").is_some()
    });
    assert!(offered, "the chosen ratio is shown");
    split_focused_session(pid);
    wait_for_sessions(pid, 2);
    wait_for_share(pid, 0.7);
}

#[test]
fn a_narrow_window_stacks_the_split() {
    let _accessibility = AccessibilitySession::enable();
    let (_app, _sshd, pid) = start_harbor();
    split_focused_session(pid);
    wait_for_share(pid, 0.6);
    let wide = session_sizes(pid);
    assert!(
        wide[0].0 == wide[1].0,
        "a wide window stays side by side, got: {wide:?}"
    );

    focus_window(pid);
    for action in [
        "hl.dsp.window.float({ action = 'enable' })",
        "hl.dsp.window.resize({ x = 760, y = 700 })",
    ] {
        let status = Command::new("hyprctl")
            .args(["dispatch", action])
            .status()
            .expect("resize window");
        assert!(status.success(), "make the window narrow");
    }
    let mut sizes = Vec::new();
    let stacked = wait_until(Duration::from_secs(8), || {
        sizes = session_sizes(pid);
        sizes.len() == 2 && sizes[0].1 == sizes[1].1 && sizes[0].0 > sizes[1].0
    });
    assert!(stacked, "a narrow window stacks the split, got: {sizes:?}");
}

#[test]
fn typing_goes_to_the_new_pane_and_back_after_a_click() {
    let _accessibility = AccessibilitySession::enable();
    let (_app, _sshd, pid) = start_harbor();
    split_focused_session(pid);
    let areas = wait_for_sessions(pid, 2);
    thread::sleep(Duration::from_millis(500));
    let type_line = |line: &str| {
        for args in [vec!["-d", "20", line], vec!["-k", "Return"]] {
            let typed = Command::new("wtype").args(args).status().expect("type");
            assert!(typed.success(), "type into the focused pane");
        }
    };
    let left_text = || {
        let text = visible_text(pid);
        text.matches("gotleftline").count()
    };
    type_line("exit");
    let closed_right = wait_until(Duration::from_secs(8), || {
        ssh_sessions_for(pid, "harbor") == 1
    });
    assert!(closed_right, "the new pane has the keyboard");

    let (ox, oy) = window_origin(pid);
    click_at(ox + areas[0].0 + 40, oy + areas[0].1 + areas[0].3 / 2);
    thread::sleep(Duration::from_millis(300));
    type_line("leftline");
    let typed = wait_until(Duration::from_secs(8), || left_text() == 1);
    assert!(typed, "a click gives the keyboard to that pane");
}
