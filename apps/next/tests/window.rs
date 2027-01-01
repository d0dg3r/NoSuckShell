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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    // Tesseract often drops a line that sits on the image edge, such as a window bar.
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-{pid}-padded.png"));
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
            .and_then(|client| client.get("size").cloned())
            .and_then(|size| {
                let values = size.as_array()?;
                Some((values[0].as_i64()?, values[1].as_i64()?))
            })
            == Some((width, height))
    });
    assert!(resized, "window size becomes {width}x{height}");
    thread::sleep(Duration::from_millis(250));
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

    fn old_dir(&self) -> PathBuf {
        self.data_home().join("NoSuckShell")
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
fn starting_the_app_uses_the_nosuckshell_next_data_directory() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.old_dir()).expect("old app directory");
    fs::write(
        home.old_dir().join("ssh-path.json"),
        "{\"sshDirOverride\":null}",
    )
    .expect("old marker");

    let app = start_app(home);
    let created = wait_until(Duration::from_secs(8), || app.home.next_dir().is_dir());

    assert!(
        created,
        "starting NoSuckShell Next creates its own data directory"
    );
    assert!(
        app.home.old_dir().join("ssh-path.json").is_file(),
        "the old NoSuckShell data directory stays in place"
    );
    assert_eq!(
        fs::read_to_string(app.home.old_dir().join("ssh-path.json")).unwrap(),
        "{\"sshDirOverride\":null}"
    );
}

#[test]
fn starting_the_app_opens_a_window_titled_nosuckshell_next() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    let opened = wait_until(Duration::from_secs(12), || {
        window_for_pid(pid)
            .and_then(|client| {
                client
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .as_deref()
            == Some("NoSuckShell Next")
    });
    assert!(
        opened,
        "starting the new app opens a window titled NoSuckShell Next"
    );
}

#[test]
fn a_wide_first_start_shows_the_side_panel_open_and_pinned_beside_the_split_workspace() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let text = visible_text(app.child.id());
    assert!(
        text.contains("sidepanel"),
        "wide window shows the side panel, got: {text}"
    );
    assert!(
        text.contains("splitworkspace") || text.contains("sblitworkspace"),
        "wide window shows the split workspace, got: {text}"
    );
    assert!(
        text.contains("pinned") || text.contains("pined") || text.contains("pinne"),
        "first start shows the side panel pinned, got: {text}"
    );
}

#[test]
fn a_narrow_window_starts_on_the_split_workspace() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    resize_window(pid, 480, 700);
    let mut text = String::new();
    let switched = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("splitworkspace") && !text.contains("sidepanel")
    });
    assert!(
        switched,
        "narrow window starts on the split workspace and does not also show the side panel, got: {text}"
    );
}

#[test]
fn an_error_stays_visible_as_a_bar_in_the_window() {
    let home = IsolatedHome::new();
    fs::write(home.next_dir(), b"not a directory").expect("block the data directory");

    let app = start_app(home);
    let text = visible_text(app.child.id());
    assert!(
        text.contains("datadirectory") || text.contains("couldnotbecreated"),
        "an error stays visible as a bar in the window, got: {text}"
    );
}
