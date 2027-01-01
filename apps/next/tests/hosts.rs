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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-hosts-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-hosts-{pid}-padded.png"));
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

#[test]
fn hosts_from_the_ssh_config_appear_in_the_side_panel() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("harbor")
    });
    assert!(
        listed,
        "a host from the SSH config appears in the side panel, got: {text}"
    );
}

#[test]
fn every_alias_on_a_multi_alias_host_line_appears() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor quay\n  User deploy\n");

    let app = start_app(home);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("harbor") && text.contains("quay")
    });
    assert!(
        listed,
        "every alias on a multi-alias Host line appears, got: {text}"
    );
}

#[test]
fn hosts_that_live_in_an_include_file_are_listed() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Include extra.conf\n");
    fs::write(
        home.ssh_dir().join("extra.conf"),
        "Host includedbox\n  User deploy\n",
    )
    .expect("include file");

    let app = start_app(home);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("includedbox")
    });
    assert!(
        listed,
        "a host that lives in an Include file is listed, got: {text}"
    );
}

#[test]
fn a_host_row_shows_the_alias_the_user_last_use_and_the_favorite_control() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("harbor")
            && text.contains("deploy")
            && text.contains("lastuse")
            && text.contains("favorite")
    });
    assert!(
        shown,
        "a host row shows the alias, the user, last use, and the favorite control, got: {text}"
    );
}

#[test]
fn a_missing_ssh_config_shows_no_hosts() {
    let home = IsolatedHome::new();
    let config = home.ssh_dir().join("config");
    assert!(
        !config.exists(),
        "the isolated home starts without an SSH config"
    );

    let app = start_app(home);
    let text = visible_text(app.child.id());
    assert!(
        text.contains("sidepanel"),
        "the side panel stays visible when the SSH config is missing, got: {text}"
    );
    assert!(
        !text.contains("harbor") && !text.contains("couldnotberead") && !text.contains("error"),
        "a missing SSH config shows no hosts, got: {text}"
    );
    assert!(
        !app.home.ssh_dir().join("config").exists(),
        "a missing SSH config is not created"
    );
}

#[test]
fn an_unreadable_ssh_config_shows_an_error_and_leaves_the_file_unchanged() {
    let home = IsolatedHome::new();
    let config = home.ssh_dir().join("config");
    let original = "Host harbor\n  User deploy\n";
    fs::write(&config, original).expect("ssh config");
    let mut permissions = fs::metadata(&config)
        .expect("config metadata")
        .permissions();
    permissions.set_mode(0o000);
    fs::set_permissions(&config, permissions).expect("make config unreadable");

    let app = start_app(home);
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("sshconfig")
            && (text.contains("couldnotberead") || text.contains("unreadable"))
    });

    let mut restored = fs::metadata(&config)
        .expect("config metadata")
        .permissions();
    restored.set_mode(0o600);
    fs::set_permissions(&config, restored).expect("restore config permissions");

    assert!(
        shown,
        "an unreadable SSH config shows an error, got: {text}"
    );
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        original,
        "an unreadable SSH config is left unchanged"
    );
}

#[test]
fn hosts_from_the_chosen_ssh_directory_appear_and_the_default_directory_does_not() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Host defaulthost\n  User local\n");
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    fs::write(chosen.join("config"), "Host chosenhost\n  User remote\n").expect("chosen config");
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    let choice = old_dir.join("ssh-path.json");
    let choice_text = format!(
        "{{\"sshDirOverride\":\"{}\"}}",
        chosen.to_str().expect("chosen path")
    );
    fs::write(&choice, &choice_text).expect("ssh directory choice");

    let app = start_app(home);
    let mut text = String::new();
    let listed = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("chosenhost")
    });
    assert!(
        listed,
        "hosts from the chosen SSH directory appear, got: {text}"
    );
    assert!(
        !text.contains("defaulthost"),
        "the default SSH directory is not used when a directory is chosen, got: {text}"
    );
    assert_eq!(
        fs::read_to_string(app.home.data_home().join("NoSuckShell/ssh-path.json")).unwrap(),
        choice_text,
        "the old SSH directory choice stays unchanged"
    );
}

#[test]
fn a_damaged_ssh_directory_choice_shows_an_error_and_does_not_use_the_default_directory() {
    let home = IsolatedHome::new();
    home.write_ssh_config("Host defaulthost\n  User local\n");
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    let choice = old_dir.join("ssh-path.json");
    let damaged = "{not json";
    fs::write(&choice, damaged).expect("damaged ssh directory choice");
    let default_config = fs::read_to_string(home.ssh_dir().join("config")).unwrap();

    let app = start_app(home);
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(6), || {
        text = visible_text(app.child.id());
        text.contains("directorychoice") && text.contains("couldnotberead")
    });
    assert!(
        shown,
        "a damaged SSH directory choice shows an error, got: {text}"
    );
    assert!(
        !text.contains("defaulthost"),
        "a damaged SSH directory choice does not fall back to the default directory, got: {text}"
    );
    assert_eq!(
        fs::read_to_string(app.home.data_home().join("NoSuckShell/ssh-path.json")).unwrap(),
        damaged,
        "a damaged SSH directory choice is left unchanged"
    );
    assert_eq!(
        fs::read_to_string(app.home.ssh_dir().join("config")).unwrap(),
        default_config,
        "the default SSH config is left unchanged"
    );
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
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn the_host_list_is_reachable_by_a_screen_reader() {
    let _accessibility = AccessibilitySession::enable();
    let home = IsolatedHome::new();
    home.write_ssh_config("Host harbor\n  User deploy\n");

    let app = start_app(home);
    wait_for_window(app.child.id());
    let mut tree = String::new();
    let reachable = wait_until(Duration::from_secs(8), || {
        tree = accessibility_tree(app.child.id());
        let lower = tree.to_lowercase();
        lower.contains("host list") && lower.contains("harbor") && lower.contains("favorite")
    });
    assert!(
        reachable,
        "the host list is reachable by a screen reader, got: {tree}"
    );
}
