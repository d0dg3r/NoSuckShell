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
    assert!(opened, "NoSuckShell Next window is open");
    found.expect("window")
}

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-session-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-session-{pid}-padded.png"));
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
    let readable = std::env::temp_dir().join(format!("nosuckshell-next-session-{pid}-ocr.png"));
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
    _home: IsolatedHome,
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
        fs::copy(format!("{}.pub", client_key.display()), dir.join("authorized_keys"))
            .expect("authorized keys");
        let script = dir.join("session.sh");
        fs::write(
            &script,
            "#!/bin/sh\nprintf 'REMOTEOPEN\\n'\nwhile IFS= read -r line; do\n  case \"$line\" in\n    size) printf 'SIZE:%s\\n' \"$(stty size)\" ;;\n    *) printf 'SESSIONGOT:%s\\n' \"$line\" ;;\n  esac\ndone\n",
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

fn wait_for_text(pid: u32, needle: &str) -> String {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains(needle)
    });
    assert!(seen, "session view shows {needle}, got: {text}");
    text
}

#[test]
fn starting_a_saved_host_opens_a_session_whose_destination_is_the_alias() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    let sshd = ThrowawaySshd::start_in(&home, &chosen, "unused");
    write_saved_host(&chosen, "harbor", sshd.port);
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    sshd.trust(&chosen.join("known_hosts"), "harbor");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "the session view shows the remote output, got: {text}"
    );

    let mut commands = Vec::new();
    let saw_alias = wait_until(Duration::from_secs(4), || {
        commands = ssh_command_lines(pid);
        commands.iter().any(|line| {
            line.split_whitespace().any(|arg| arg == "harbor") && !line.contains("127.0.0.1")
        })
    });
    assert!(
        saw_alias,
        "the session starts system ssh with the host alias, got: {commands:?}"
    );
}

fn generate_locked_key(path: &Path, passphrase: &str) {
    let status = Command::new("ssh-keygen")
        .args([
            "-t",
            "ed25519",
            "-f",
            path.to_str().unwrap(),
            "-N",
            passphrase,
            "-q",
        ])
        .status()
        .expect("ssh-keygen");
    assert!(status.success(), "generate a throwaway locked key");
    let mut permissions = fs::metadata(path).expect("key metadata").permissions();
    permissions.set_mode(0o600);
    fs::set_permissions(path, permissions).expect("private key mode");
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

#[test]
fn a_passphrase_question_can_be_answered_in_the_session_view() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    let sshd = ThrowawaySshd::start_in(&home, &chosen, "unused");
    let locked = chosen.join("id_locked");
    generate_locked_key(&locked, "nss-throwaway");
    fs::copy(format!("{}.pub", locked.display()), home.path().join("sshd/authorized_keys"))
        .expect("authorized locked key");
    let config = format!(
        "Host harbor\n  HostName 127.0.0.1\n  Port {}\n  User {}\n  IdentityFile {}\n  IdentitiesOnly yes\n",
        sshd.port,
        std::env::var("USER").unwrap_or_else(|_| "joe".to_string()),
        locked.display(),
    );
    fs::write(chosen.join("config"), config).expect("ssh config");
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    sshd.trust(&chosen.join("known_hosts"), "harbor");

    let mut app = start_app(home);
    // The agent must not answer the passphrase for this session.
    let _ = &mut app;
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let prompt = wait_for_text(pid, "passphrase");
    assert!(
        prompt.contains("passphrase"),
        "the passphrase question stays visible in the session view, got: {prompt}"
    );
    type_session_line(pid, "nss-throwaway");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "answering the passphrase opens the session, got: {text}"
    );
}

fn prepare_chosen_host(home: &IsolatedHome, alias: &str) -> (PathBuf, ThrowawaySshd) {
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(home, &chosen);
    let sshd = ThrowawaySshd::start_in(home, &chosen, "unused");
    write_saved_host(&chosen, alias, sshd.port);
    (chosen, sshd)
}

#[test]
fn trust_host_confirms_the_host_key_question() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let prompt = wait_for_text(pid, "sha256");
    assert!(
        prompt.contains("sha256"),
        "the host-key question stays visible in the session view, got: {prompt}"
    );
    let trusted = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Trust host")
    });
    assert!(trusted, "Trust host is offered for the host-key question");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "Trust host confirms the question and the session continues, got: {text}"
    );
    let known = fs::read_to_string(chosen.join("known_hosts")).unwrap_or_default();
    assert!(
        known.contains("ssh-ed25519") || known.contains("ecdsa") || known.contains("ssh-"),
        "confirming Trust host records the key in the chosen known_hosts"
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

#[test]
fn trust_host_confirms_a_host_key_question_that_is_not_in_english() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = write_ssh_standin(
        &home.path().join("bin"),
        "#!/bin/sh\nprintf 'Die Echtheit des Ziels kann nicht festgestellt werden.\\n'\nprintf 'ED25519 fingerprint SHA256:standingin\\n'\nprintf 'Sind Sie sicher, dass die Verbindung fortgesetzt werden soll?\\n'\nIFS= read -r answer\ncase \"$answer\" in\n  yes|YES) printf 'REMOTEOPEN\\n' ;;\n  *) printf 'REFUSED\\n'; exit 1 ;;\nesac\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    );

    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let prompt = wait_for_text(pid, "sha256");
    assert!(
        prompt.contains("sha256"),
        "the host-key question stays visible when it is not in English, got: {prompt}"
    );
    let trusted = wait_until(Duration::from_secs(8), || {
        activate_control(pid, "Trust host")
    });
    assert!(
        trusted,
        "Trust host is offered when the host-key question is not in English"
    );
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "Trust host confirms a host-key question that is not in English, got: {text}"
    );
}

fn write_host_policy(data_home: &Path, alias: &str, policy: &str) {
    let dir = data_home.join("NoSuckShell Next");
    fs::create_dir_all(&dir).expect("next data directory");
    fs::write(
        dir.join("host-metadata.json"),
        format!(
            "{{\"hosts\":{{\"{alias}\":{{\"strictHostKeyPolicy\":\"{policy}\"}}}}}}"
        ),
    )
    .expect("host metadata");
}

#[test]
fn accept_new_trusts_a_new_host_key_without_trust_host() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    write_host_policy(&home.data_home(), "harbor", "accept-new");
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "accept-new opens the session without Trust host, got: {text}"
    );
    assert!(
        !activate_control(pid, "Trust host"),
        "accept-new does not ask for Trust host"
    );
    let known = fs::read_to_string(chosen.join("known_hosts")).unwrap_or_default();
    assert!(
        known.contains("ssh-") || known.contains("ecdsa"),
        "accept-new records the new key in the chosen known_hosts, got: {known}"
    );
}

#[test]
fn a_changed_host_key_fails_and_is_shown() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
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

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let text = wait_for_text(pid, "hostkeyhaschanged");
    assert!(
        text.contains("hostkeyhaschanged"),
        "a changed host key is shown, got: {text}"
    );
    let later = visible_text(pid);
    assert!(
        !later.contains("remoteopen"),
        "a changed host key does not open the session, got: {later}"
    );
}

#[test]
fn a_missing_ssh_client_shows_a_clear_error_and_opens_no_session() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let empty = home.path().join("empty-bin");
    fs::create_dir_all(&empty).expect("empty path");

    let app = start_app_with_path(home, Some(empty.to_str().unwrap()));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let text = wait_for_text(pid, "sshclientwasnotfound");
    assert!(
        text.contains("sshclientwasnotfound"),
        "a missing ssh client shows a clear error, got: {text}"
    );
    let later = visible_text(pid);
    assert!(
        !later.contains("remoteopen"),
        "a missing ssh client does not open a session, got: {later}"
    );
}

fn resize_window(pid: u32, width: i64, height: i64) {
    focus_window(pid);
    let float = Command::new("hyprctl")
        .args(["dispatch", "hl.dsp.window.float({ action = 'enable' })"])
        .status()
        .expect("float window");
    assert!(float.success(), "float the NoSuckShell Next window");
    let resize = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.window.resize({{ x = {width}, y = {height} }})"),
        ])
        .status()
        .expect("resize window");
    assert!(resize.success(), "resize the NoSuckShell Next window");
    let resized = wait_until(Duration::from_secs(4), || {
        window_for_pid(pid)
            .and_then(|window| window.get("size").cloned())
            .and_then(|size| {
                let width_now = size.get(0)?.as_i64()?;
                let height_now = size.get(1)?.as_i64()?;
                Some((width_now - width).abs() <= 2 && (height_now - height).abs() <= 2)
            })
            .unwrap_or(false)
    });
    assert!(resized, "window size becomes {width}x{height}");
}

fn reported_size(pid: u32) -> Option<(u32, u32)> {
    let text = window_text(pid);
    let marker = text.to_uppercase();
    let (index, width) = marker
        .rfind("SIZE:")
        .map(|index| (index, 5))
        .or_else(|| marker.rfind("IZE:").map(|index| (index, 4)))?;
    let rest = &text[index + width..];
    let mut numbers = rest
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty());
    let rows = numbers.next()?.parse().ok()?;
    let cols = numbers.next()?.parse().ok()?;
    Some((rows, cols))
}

#[test]
fn the_session_view_follows_the_pane_size() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    sshd.trust(&chosen.join("known_hosts"), "harbor");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    type_session_line(pid, "size");
    let mut first = None;
    let saw_first = wait_until(Duration::from_secs(8), || {
        first = reported_size(pid);
        first.is_some()
    });
    assert!(saw_first, "the remote reports the session size");
    let (rows, cols) = first.expect("first size");
    assert!(rows > 1 && cols > 1, "the session reports rows and columns");

    resize_window(pid, 980, 640);
    thread::sleep(Duration::from_millis(400));
    type_session_line(pid, "size");
    let mut second = None;
    let changed = wait_until(Duration::from_secs(8), || {
        second = reported_size(pid);
        second.is_some_and(|size| size != (rows, cols))
    });
    assert!(
        changed,
        "the session view follows the pane size, before {rows}x{cols}, after {second:?}"
    );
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

#[test]
fn the_platform_default_ssh_directory_is_used_without_dash_f() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    write_saved_host(&home.ssh_dir(), "harbor", 22);
    let log = home.path().join("ssh-argv");
    let path = recording_ssh(&home.path().join("bin"), &log);

    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    let argv = fs::read_to_string(&log).expect("recorded ssh arguments");
    assert!(
        argv.split_whitespace().any(|arg| arg == "harbor"),
        "the session passes the host alias, got: {argv}"
    );
    assert!(
        !argv.split_whitespace().any(|arg| arg == "-F"),
        "the platform default SSH directory is passed without -F, got: {argv}"
    );
}

#[test]
fn a_chosen_ssh_directory_is_passed_with_dash_f_and_its_known_hosts() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    write_host_policy(&home.data_home(), "harbor", "accept-new");
    let default_known = home.ssh_dir().join("known_hosts");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");

    let mut commands = Vec::new();
    let saw_config = wait_until(Duration::from_secs(4), || {
        commands = ssh_command_lines(pid);
        commands.iter().any(|line| {
            line.contains(" -F ") && line.contains(&chosen.join("config").display().to_string())
        })
    });
    assert!(
        saw_config,
        "a chosen SSH directory is passed with -F, got: {commands:?}"
    );
    let known = fs::read_to_string(chosen.join("known_hosts")).unwrap_or_default();
    assert!(
        known.contains("ssh-") || known.contains("ecdsa"),
        "known_hosts comes from the chosen SSH directory, got: {known}"
    );
    assert!(
        !default_known.exists(),
        "the default known_hosts is not written when another SSH directory is chosen"
    );
    let _ = sshd;
}

#[test]
fn a_password_question_can_be_answered_in_the_session_view() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    choose_ssh_directory(&home, &chosen);
    write_saved_host(&chosen, "harbor", 22);
    let path = write_ssh_standin(
        &home.path().join("bin"),
        "#!/bin/sh\nprintf 'Password: '\nIFS= read -r answer\nif [ \"$answer\" = 'nss-throwaway' ]; then\n  printf 'REMOTEOPEN\\n'\nelse\n  printf 'DENIED\\n'\n  exit 1\nfi\nwhile IFS= read -r line; do\n  printf 'SESSIONGOT:%s\\n' \"$line\"\ndone\n",
    );

    let app = start_app_with_path(home, Some(&path));
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let prompt = wait_for_text(pid, "password");
    assert!(
        prompt.contains("password"),
        "the password question stays visible in the session view, got: {prompt}"
    );
    type_session_line(pid, "nss-throwaway");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "answering the password opens the session, got: {text}"
    );
}

#[test]
fn typing_in_the_session_view_reaches_the_remote() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    sshd.trust(&chosen.join("known_hosts"), "127.0.0.1");
    sshd.trust(&chosen.join("known_hosts"), "harbor");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    wait_for_text(pid, "remoteopen");
    type_session_line(pid, "pingline");
    let text = wait_for_text(pid, "essiongotpingline");
    assert!(
        text.contains("essiongotpingline"),
        "input typed in the session view reaches the remote, got: {text}"
    );
}

#[test]
fn a_host_key_policy_saved_in_the_organization_ui_is_the_policy_the_session_uses() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    let old_metadata = chosen.join("nosuckshell.metadata.json");
    let old_contents = "{\"hosts\":{\"harbor\":{\"strictHostKeyPolicy\":\"ask\"}}}\n";
    fs::write(&old_metadata, old_contents).expect("old metadata");
    let next_metadata = home
        .data_home()
        .join("NoSuckShell Next")
        .join("host-metadata.json");
    let config = fs::read_to_string(chosen.join("config")).expect("ssh config");
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");

    let selected = wait_until(Duration::from_secs(6), || activate_control(pid, "Select harbor"));
    assert!(selected, "select the saved host before setting its host-key policy");
    let saved = wait_until(Duration::from_secs(6), || {
        activate_control(pid, "Host-key accept-new harbor")
    });
    assert!(saved, "save accept-new from the organization UI");
    let policy_saved = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(&next_metadata)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|value| {
                value
                    .get("hosts")
                    .and_then(|hosts| hosts.get("harbor"))
                    .and_then(|host| host.get("strictHostKeyPolicy"))
                    .and_then(|policy| policy.as_str())
                    .map(|policy| policy == "accept-new")
            })
            == Some(true)
    });
    assert!(
        policy_saved,
        "the organization UI saves accept-new in host-metadata.json, file: {:?}",
        fs::read_to_string(&next_metadata).ok()
    );

    start_saved_host(pid, "harbor");
    let text = wait_for_text(pid, "remoteopen");
    assert!(
        text.contains("remoteopen"),
        "accept-new saved in the organization UI opens the session without Trust host, got: {text}"
    );
    assert!(
        !activate_control(pid, "Trust host"),
        "the session uses the organization UI policy and does not ask for Trust host"
    );
    assert_eq!(
        fs::read_to_string(&old_metadata).unwrap(),
        old_contents,
        "the old SSH-directory metadata file stays unchanged"
    );
    assert_eq!(
        fs::read_to_string(chosen.join("config")).unwrap(),
        config,
        "saving the host-key policy leaves the SSH config unchanged"
    );
}

#[test]
fn an_old_ssh_directory_host_key_policy_is_not_used_by_the_session() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    let (chosen, sshd) = prepare_chosen_host(&home, "harbor");
    let old_metadata = chosen.join("nosuckshell.metadata.json");
    let old_contents = "{\"hosts\":{\"harbor\":{\"strictHostKeyPolicy\":\"accept-new\"}}}\n";
    fs::write(&old_metadata, old_contents).expect("old metadata");
    let _ = sshd;

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_text(pid, "harbor");
    start_saved_host(pid, "harbor");
    let prompt = wait_for_text(pid, "sha256");
    assert!(
        prompt.contains("sha256"),
        "the session asks when the organization metadata has no accept-new policy, got: {prompt}"
    );
    assert_eq!(
        fs::read_to_string(&old_metadata).unwrap(),
        old_contents,
        "the old SSH-directory metadata file stays unchanged"
    );
}
