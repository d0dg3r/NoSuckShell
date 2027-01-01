use std::fs;
use std::net::TcpListener;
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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-hetzner-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-hetzner-{pid}-padded.png"));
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
    let scaled = scale_for_ocr(&padded, pid);
    // The side panel is read on its own. Text of the split workspace next to it garbles its lines.
    let mut text = String::new();
    for area in ["760x0+0+0", "0x0+0+0"] {
        let part = scaled.with_extension("part.png");
        let crop = Command::new("magick")
            .args([scaled.to_str().unwrap(), "-crop", area, "+repage", part.to_str().unwrap()])
            .status()
            .expect("crop the window capture");
        assert!(crop.success(), "crop the window capture");
        let ocr = Command::new("tesseract")
            .args([part.to_str().unwrap(), "stdout", "--psm", "6"])
            .output()
            .expect("tesseract");
        text.push_str(&String::from_utf8_lossy(&ocr.stdout));
    }
    text
}

const OCR_SCALE: i32 = 2;

fn scale_for_ocr(padded: &Path, pid: u32) -> PathBuf {
    let scaled = std::env::temp_dir().join(format!("nosuckshell-next-hetzner-{pid}-ocr.png"));
    let status = Command::new("magick")
        .args([
            padded.to_str().unwrap(),
            "-resize",
            "200%",
            scaled.to_str().unwrap(),
        ])
        .status()
        .expect("scale the window capture");
    assert!(
        status.success() && scaled.is_file(),
        "scale the window capture"
    );
    scaled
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
    _api: Option<ApiStandIn>,
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_app(home: IsolatedHome) -> RunningApp {
    start_app_with_env(home, &[])
}

fn start_app_with_env(home: IsolatedHome, extra: &[(&str, &str)]) -> RunningApp {
    let api = if extra
        .iter()
        .any(|(key, _)| *key == "NOSUCKSHELL_HETZNER_API")
    {
        None
    } else {
        let log = home.path().join("hetzner-api.log");
        Some(start_api_stand_in(&log))
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"));
    command
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("WAYLAND_DISPLAY", "wayland-1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(api) = &api {
        command.env("NOSUCKSHELL_HETZNER_API", &api.url);
    }
    for (key, value) in extra {
        command.env(key, value);
    }
    let stderr = fs::File::create(std::env::temp_dir().join("nosuckshell-next-hetzner-stderr.log"))
        .expect("stderr log");
    command.stderr(Stdio::from(stderr));
    let child = command.spawn().expect("start nosuckshell-next");
    RunningApp {
        child,
        home,
        _api: api,
    }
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

const OCR_PAD: i32 = 40;

fn capture_window(pid: u32) -> PathBuf {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-hetzner-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-hetzner-{pid}-padded.png"));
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
    scale_for_ocr(&padded, pid)
}

fn ocr_words(shot: &Path) -> Vec<(String, i32, i32, i32, i32)> {
    // Every clicked control is in the side panel.
    let panel = shot.with_extension("panel.png");
    let crop = Command::new("magick")
        .args([shot.to_str().unwrap(), "-crop", "760x0+0+0", "+repage", panel.to_str().unwrap()])
        .status()
        .expect("crop the window capture");
    assert!(crop.success(), "crop the window capture");
    let output = Command::new("tesseract")
        .args([panel.to_str().unwrap(), "stdout", "--psm", "6", "tsv"])
        .output()
        .expect("tesseract tsv");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut words = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index == 0 {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let word = cols[11].trim();
        if word.is_empty() {
            continue;
        }
        let left = cols[6].parse::<i32>().unwrap_or(0) / OCR_SCALE - OCR_PAD;
        let top = cols[7].parse::<i32>().unwrap_or(0) / OCR_SCALE - OCR_PAD;
        let width = cols[8].parse::<i32>().unwrap_or(0) / OCR_SCALE;
        let height = cols[9].parse::<i32>().unwrap_or(0) / OCR_SCALE;
        words.push((word.to_string(), left, top, width, height));
    }
    words
}

fn click_screen(x: i32, y: i32) {
    // Creating the virtual mouse can move the cursor, so place it after the device exists.
    let script = format!(
        "import subprocess, time\nfrom evdev import UInput, ecodes as e\nui=UInput({{e.EV_KEY:[e.BTN_LEFT], e.EV_REL:[e.REL_X, e.REL_Y]}}, name='nss-test-mouse')\ntime.sleep(0.45)\nsubprocess.check_call(['hyprctl','dispatch','hl.dsp.cursor.move({{ x = {x}, y = {y} }})'])\ntime.sleep(0.12)\nui.write(e.EV_KEY, e.BTN_LEFT, 1); ui.syn(); time.sleep(0.12)\nui.write(e.EV_KEY, e.BTN_LEFT, 0); ui.syn()\ntime.sleep(0.05)\nui.close()\n"
    );
    let click = Command::new("python3")
        .args(["-c", &script])
        .status()
        .expect("click");
    assert!(click.success(), "click");
    thread::sleep(Duration::from_millis(400));
}

fn float_window(pid: u32) {
    focus_window(pid);
    let floated = Command::new("hyprctl")
        .args(["dispatch", "hl.dsp.window.float({ action = 'enable' })"])
        .status()
        .expect("float window");
    assert!(floated.success(), "float the NoSuckShell Next window");
    thread::sleep(Duration::from_millis(200));
}

fn click_label(pid: u32, label: &str) {
    click_label_occurrence(pid, label, false);
}

fn click_last_label(pid: u32, label: &str) {
    click_label_occurrence(pid, label, true);
}

fn click_label_occurrence(pid: u32, label: &str, last: bool) {
    float_window(pid);
    let shot = capture_window(pid);
    let words = ocr_words(&shot);
    let needle: String = label
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let mut found = None;
    for start in 0..words.len() {
        let mut joined = String::new();
        let mut left = words[start].1;
        let mut top = words[start].2;
        let mut right = words[start].1 + words[start].3;
        let mut bottom = words[start].2 + words[start].4;
        for word in words.iter().skip(start).take(4) {
            joined.push_str(
                &word
                    .0
                    .to_lowercase()
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric())
                    .collect::<String>(),
            );
            left = left.min(word.1);
            top = top.min(word.2);
            right = right.max(word.1 + word.3);
            bottom = bottom.max(word.2 + word.4);
            if joined == needle {
                found = Some((left, top, right - left, bottom - top));
                if !last {
                    break;
                }
            }
            if joined.len() >= needle.len() {
                break;
            }
        }
        if found.is_some() && !last {
            break;
        }
    }
    let Some((left, top, width, height)) = found else {
        let seen: Vec<String> = words.into_iter().map(|(word, ..)| word).collect();
        panic!("label {label} is visible, saw: {seen:?}");
    };
    let window = wait_for_window(pid);
    let at = window.get("at").and_then(|v| v.as_array()).expect("at");
    let origin_x = at[0].as_i64().expect("x") as i32;
    let origin_y = at[1].as_i64().expect("y") as i32;
    click_screen(origin_x + left + width / 2, origin_y + top + height / 2);
}

fn type_text(text: &str) {
    let status = Command::new("wtype").arg(text).status().expect("type text");
    assert!(status.success(), "type {text}");
    thread::sleep(Duration::from_millis(150));
}

fn next_files_contain(dir: &Path, needle: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Ok(text) = fs::read_to_string(&path) {
                if text.contains(needle) {
                    return true;
                }
            }
        }
    }
    false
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
fn hetzner_cloud_is_reachable_from_the_side_panel() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.old_dir()).expect("old app directory");
    let old_hetzner = home.path().join(".ssh");
    fs::create_dir_all(&old_hetzner).expect("old ssh directory");
    fs::write(
        old_hetzner.join("nosuckshell.hetzner.v1.json"),
        "{\"projects\":{}}",
    )
    .expect("old hetzner file");

    let app = start_app(home);
    let text = visible_text(app.child.id());
    assert!(
        text.contains("hetznercloud"),
        "Hetzner Cloud is reachable from the side panel, got: {text}"
    );
    assert_eq!(
        fs::read_to_string(old_hetzner.join("nosuckshell.hetzner.v1.json")).unwrap(),
        "{\"projects\":{}}",
        "the old Hetzner file stays unchanged"
    );
}

#[test]
fn a_hetzner_project_can_be_added_and_the_stored_token_is_not_shown_again() {
    let home = IsolatedHome::new();
    let old_ssh = home.path().join(".ssh");
    fs::create_dir_all(&old_ssh).expect("old ssh directory");
    fs::write(
        old_ssh.join("nosuckshell.hetzner.v1.json"),
        "{\"kept\":true}",
    )
    .expect("old hetzner file");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = String::new();
    let opened = wait_until(Duration::from_secs(12), || {
        click_label(pid, "hetznercloud");
        text = visible_text(pid);
        text.contains("addproject") || text.contains("addaproject")
    });
    assert!(opened, "Hetzner Cloud offers adding a project, got: {text}");

    click_label(pid, "addproject");
    let form_open = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("projectname") && text.contains("save")
    });
    assert!(form_open, "the add-project form is shown, got: {text}");
    click_last_label(pid, "projectname");
    type_text("Laboratory");
    click_last_label(pid, "apitoken");
    type_text("nss-test-token-alpha");
    click_label(pid, "save");

    let saved = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("laboratory")
    });
    assert!(saved, "the added project name is shown, got: {text}");
    assert!(
        !text.contains("nss-test-token-alpha") && !text.contains("nsstesttokenalpha"),
        "the stored token is not shown again, got: {text}"
    );
    assert!(
        next_files_contain(&app.home.next_dir(), "Laboratory"),
        "the project is stored in the NoSuckShell Next data directory"
    );
    assert_eq!(
        fs::read_to_string(old_ssh.join("nosuckshell.hetzner.v1.json")).unwrap(),
        "{\"kept\":true}"
    );
}

fn open_hetzner_cloud(pid: u32) -> String {
    let mut text = String::new();
    let opened = wait_until(Duration::from_secs(12), || {
        click_label(pid, "hetznercloud");
        text = visible_text(pid);
        text.contains("addproject")
    });
    assert!(opened, "Hetzner Cloud offers adding a project, got: {text}");
    text
}

#[test]
fn editing_a_hetzner_project_keeps_the_token_when_the_token_field_is_left_empty() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    }
  ]
}"#,
    )
    .expect("seed project");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    assert!(
        text.contains("laboratory"),
        "the stored project is shown, got: {text}"
    );
    assert!(
        !text.contains("nsstesttokenalpha"),
        "the stored token is not shown, got: {text}"
    );

    click_label(pid, "editproject");
    let form_open = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("projectname") && text.contains("save")
    });
    assert!(form_open, "the edit form is shown, got: {text}");
    assert!(
        !text.contains("nsstesttokenalpha"),
        "editing does not show the stored token, got: {text}"
    );

    // The edit form shows the current name in the field, not the placeholder.
    click_last_label(pid, "laboratory");
    let cleared = Command::new("wtype")
        .args(["-M", "ctrl", "a", "-m", "ctrl"])
        .status()
        .expect("select name");
    assert!(cleared.success(), "select the project name");
    type_text("Workshop");
    click_label(pid, "save");

    let renamed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("workshop")
    });
    assert!(renamed, "the edited project name is shown, got: {text}");
    assert!(
        !text.contains("nsstesttokenalpha"),
        "the stored token is not shown after editing, got: {text}"
    );
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(stored.contains("Workshop"), "the edited name is stored");
    assert!(
        stored.contains("nss-test-token-alpha"),
        "leaving the token field empty keeps the stored token"
    );
}

fn seed_laboratory(home: &IsolatedHome) {
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    }
  ]
}"#,
    )
    .expect("seed project");
}

#[test]
fn a_hetzner_project_is_removed_only_after_confirmation() {
    let home = IsolatedHome::new();
    seed_laboratory(&home);
    let old_ssh = home.path().join(".ssh");
    fs::create_dir_all(&old_ssh).expect("old ssh directory");
    fs::write(
        old_ssh.join("nosuckshell.hetzner.v1.json"),
        "{\"kept\":true}",
    )
    .expect("old hetzner file");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    assert!(
        text.contains("laboratory"),
        "the stored project is shown, got: {text}"
    );

    click_label(pid, "removeproject");
    let asked = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("removethisproject") && text.contains("keepproject")
    });
    assert!(asked, "removing a project asks first, got: {text}");
    assert!(
        text.contains("laboratory"),
        "the project stays visible until removal is confirmed, got: {text}"
    );

    click_label(pid, "keepproject");
    let kept = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("laboratory") && !text.contains("removethisproject")
    });
    assert!(kept, "cancelling keeps the project, got: {text}");
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        stored.contains("Laboratory"),
        "cancelling leaves the stored project"
    );

    click_label(pid, "removeproject");
    let asked_again = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("confirmremove")
    });
    assert!(asked_again, "removing a project asks again, got: {text}");
    click_label(pid, "confirmremove");

    let removed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        !text.contains("laboratory")
    });
    assert!(removed, "the confirmed project is removed, got: {text}");
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        !stored.contains("Laboratory"),
        "the confirmed project is no longer stored"
    );
    assert_eq!(
        fs::read_to_string(old_ssh.join("nosuckshell.hetzner.v1.json")).unwrap(),
        "{\"kept\":true}"
    );
}

#[test]
fn several_hetzner_projects_are_kept_and_one_project_is_active() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    },
    {
      "id": "project-2",
      "name": "Workshop",
      "api_token": "nss-test-token-beta"
    }
  ]
}"#,
    )
    .expect("seed projects");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    assert!(
        text.contains("laboratory") && text.contains("workshop"),
        "both projects are shown, got: {text}"
    );
    assert!(
        text.contains("selectedlaboratory") && !text.contains("selectedworkshop"),
        "Laboratory is the active project, got: {text}"
    );
    assert!(
        !text.contains("nsstesttokenalpha") && !text.contains("nsstesttokenbeta"),
        "stored tokens are not shown, got: {text}"
    );

    click_label(pid, "usethisproject");
    let switched = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("selectedworkshop") && !text.contains("selectedlaboratory")
    });
    assert!(switched, "Workshop becomes the active project, got: {text}");
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        stored.contains("\"active_project_id\": \"project-2\"")
            || stored.contains("\"active_project_id\":\"project-2\""),
        "the active project is stored"
    );
}

struct ApiStandIn {
    child: Child,
    url: String,
    log: PathBuf,
}

impl Drop for ApiStandIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_api_stand_in(log: &Path) -> ApiStandIn {
    start_api_stand_in_with_flag(log, None)
}

fn start_api_stand_in_with_flag(log: &Path, flag: Option<&Path>) -> ApiStandIn {
    start_api_stand_in_with_options(log, flag, 0.0)
}

fn start_api_stand_in_with_options(log: &Path, flag: Option<&Path>, delay_secs: f64) -> ApiStandIn {
    let listener = TcpListener::bind("127.0.0.1:0").expect("free port");
    let port = listener.local_addr().expect("port").port();
    drop(listener);
    let script = r#"
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

port = int(sys.argv[1])
log_path = sys.argv[2]

def server(server_id, name, status, ipv4, ipv6, kind, cores, memory, disk, datacenter, image):
    return {
        "id": server_id,
        "name": name,
        "status": status,
        "public_net": {"ipv4": {"ip": ipv4}, "ipv6": {"ip": ipv6}},
        "server_type": {"name": kind, "cores": cores, "memory": memory, "disk": disk},
        "datacenter": {"name": datacenter},
        "image": {"description": image},
    }

flag_path = sys.argv[3] if len(sys.argv) > 3 else ""
delay_secs = float(sys.argv[4]) if len(sys.argv) > 4 and sys.argv[4] else 0

def alpha_servers():
    status = "stopped" if flag_path and __import__("os").path.exists(flag_path) else "running"
    return [
        server(41, "Webone", status, "198.51.100.20", "2001:db8:1::20", "cpxsrv", 3, 8, 80, "nbgbrook", "debianimage"),
        server(42, "Offbox", "off", "198.51.100.42", "2001:db8:1::42", "cxmini", 1, 2, 20, "helbrook", "alpinimage"),
    ]

by_token = {
    "nss-test-token-beta": [
        server(77, "Otherbox", "off", "198.51.100.77", "2001:db8:1::77", "cxbox", 2, 4, 40, "fsnbrook", "ubuntuimage"),
    ],
    "nss-test-token-gamma": [
        server(88, "Thirdbox", "off", "198.51.100.88", "2001:db8:1::88", "cxthird", 2, 4, 40, "ashbrook", "rockimage"),
    ],
}

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        auth = self.headers.get("Authorization", "")
        token = auth[7:] if auth.startswith("Bearer ") else ""
        with open(log_path, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"method": "GET", "path": self.path, "token": token}) + "\n")
        if self.path.startswith("/v1/servers"):
            if delay_secs:
                __import__("time").sleep(delay_secs)
            servers = alpha_servers() if token == "nss-test-token-alpha" else by_token.get(token, [])
            body = json.dumps({
                "servers": servers,
                "meta": {"pagination": {"last_page": 1}},
            }).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        auth = self.headers.get("Authorization", "")
        token = auth[7:] if auth.startswith("Bearer ") else ""
        length = int(self.headers.get("Content-Length", "0") or 0)
        if length:
            self.rfile.read(length)
        with open(log_path, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"method": "POST", "path": self.path, "token": token}) + "\n")
        if "/actions/" in self.path:
            body = b'{"action":{"status":"running"}}'
            self.send_response(201)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.end_headers()

    def log_message(self, *_args):
        pass

HTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;
    let flag_arg = flag
        .map(|path| path.to_str().unwrap().to_string())
        .unwrap_or_default();
    let child = Command::new("python3")
        .args([
            "-c",
            script,
            &port.to_string(),
            log.to_str().unwrap(),
            &flag_arg,
            &delay_secs.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start Hetzner API stand-in");
    let url = format!("http://127.0.0.1:{port}");
    let ready = wait_until(Duration::from_secs(3), || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    assert!(ready, "Hetzner API stand-in is listening");
    ApiStandIn {
        child,
        url,
        log: log.to_path_buf(),
    }
}

#[test]
fn hetzner_inventory_shows_only_the_active_project_servers_with_the_kept_fields() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    },
    {
      "id": "project-2",
      "name": "Workshop",
      "api_token": "nss-test-token-beta"
    }
  ]
}"#,
    )
    .expect("seed projects");
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in(&log);

    let app = start_app_with_env(home, &[("NOSUCKSHELL_HETZNER_API", api.url.as_str())]);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    let loaded = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webone")
    });
    assert!(loaded, "the active project server is shown, got: {text}");
    for field in [
        "webone",
        "running",
        "1985110020",
        "2001db8120",
        "cpxsrv",
        "3cpu",
        "8gb",
        "80gb",
        "nbgbrook",
        "debianimage",
    ] {
        assert!(
            text.contains(field),
            "server field {field} is shown, got: {text}"
        );
    }
    assert!(
        !text.contains("otherbox"),
        "the inactive project server is not shown, got: {text}"
    );
    let seen = fs::read_to_string(&api.log).unwrap_or_default();
    assert!(
        seen.contains("nss-test-token-alpha"),
        "inventory uses the active project token"
    );
    assert!(
        !seen.contains("nss-test-token-beta"),
        "inventory does not use the inactive project token"
    );

    click_label(pid, "usethisproject");
    let switched = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("otherbox") && !text.contains("webone")
    });
    assert!(
        switched,
        "switching the active project shows only that project's servers, got: {text}"
    );
    for field in [
        "otherbox",
        "off",
        "1985110077",
        "2001db8177",
        "cxbox",
        "2cpu",
        "4gb",
        "40gb",
        "fsnbrook",
        "ubuntuimage",
    ] {
        assert!(
            text.contains(field),
            "switched server field {field} is shown, got: {text}"
        );
    }
}

#[test]
fn hetzner_inventory_can_be_searched_favorited_filtered_and_refreshed() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    }
  ]
}"#,
    )
    .expect("seed project");
    let log = home.path().join("hetzner-api.log");
    let flag = home.path().join("refresh-flag");
    let api = start_api_stand_in_with_flag(&log, Some(&flag));

    let app = start_app_with_env(home, &[("NOSUCKSHELL_HETZNER_API", api.url.as_str())]);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    let loaded = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webone") && text.contains("offbox")
    });
    assert!(loaded, "both active-project servers are shown, got: {text}");

    click_last_label(pid, "searchservers");
    type_text("Webone");
    let searched = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("webone") && !text.contains("offbox")
    });
    assert!(searched, "search keeps the matching server, got: {text}");

    // After a search, the first Webone is the text still in the search field.
    // A busy machine can focus the field after the keys were sent, so clear it again if needed.
    let mut both = false;
    for _ in 0..3 {
        click_label(pid, "webone");
        let cleared = Command::new("wtype")
            .args(["-M", "ctrl", "a", "-m", "ctrl", "-k", "BackSpace"])
            .status()
            .expect("clear search");
        assert!(cleared.success(), "clear the server search");
        both = wait_until(Duration::from_secs(4), || {
            text = visible_text(pid);
            text.contains("webone") && text.contains("offbox")
        });
        if both {
            break;
        }
    }
    assert!(both, "clearing search shows both servers, got: {text}");

    click_last_label(pid, "markfavorite");
    let favorited = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("removefavorite")
    });
    assert!(favorited, "a server can be marked favorite, got: {text}");
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        stored.contains("42"),
        "the favorite is stored for the active project"
    );

    click_label(pid, "favoritesonly");
    let filtered = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("offbox") && !text.contains("webone")
    });
    assert!(
        filtered,
        "favorites only shows the favorite server, got: {text}"
    );

    click_label(pid, "showallservers");
    let all = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("webone") && text.contains("offbox")
    });
    assert!(
        all,
        "showing all servers restores the inventory, got: {text}"
    );

    fs::write(&flag, "refresh").expect("refresh flag");
    click_label(pid, "refreshservers");
    let refreshed = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("stopped")
    });
    assert!(refreshed, "refresh loads the current servers, got: {text}");
}

fn api_log_has(log: &Path, method: &str, path: &str) -> bool {
    let Ok(raw) = fs::read_to_string(log) else {
        return false;
    };
    raw.lines().any(|line| {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return false;
        };
        value.get("method").and_then(|v| v.as_str()) == Some(method)
            && value.get("path").and_then(|v| v.as_str()) == Some(path)
            && value.get("token").and_then(|v| v.as_str()) == Some("nss-test-token-alpha")
    })
}

#[test]
fn hetzner_power_actions_follow_server_status_and_stop_and_reset_ask_first() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token": "nss-test-token-alpha"
    }
  ]
}"#,
    )
    .expect("seed project");
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in(&log);

    let app = start_app_with_env(home, &[("NOSUCKSHELL_HETZNER_API", api.url.as_str())]);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    let loaded = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webone") && text.contains("offbox")
    });
    assert!(loaded, "both servers are shown, got: {text}");
    assert!(
        text.contains("startserver"),
        "Start is available when a server is not running, got: {text}"
    );
    for action in [
        "shutdownserver",
        "stopserver",
        "rebootserver",
        "resetserver",
    ] {
        assert!(
            text.contains(action),
            "{action} is available when a server is running, got: {text}"
        );
    }

    click_label(pid, "startserver");
    let started = wait_until(Duration::from_secs(6), || {
        api_log_has(&api.log, "POST", "/v1/servers/42/actions/poweron")
    });
    assert!(started, "Start sends poweron for the stopped server");

    click_label(pid, "stopserver");
    let asked = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("stopthisserver")
    });
    assert!(asked, "Stop asks first, got: {text}");
    assert!(
        !api_log_has(&api.log, "POST", "/v1/servers/41/actions/poweroff"),
        "Stop does not run before confirmation"
    );
    click_label(pid, "keepserverrunning");
    let kept = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        !text.contains("stopthisserver")
    });
    assert!(
        kept,
        "cancelling Stop leaves the server running, got: {text}"
    );

    click_label(pid, "stopserver");
    let asked_again = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("confirmstop")
    });
    assert!(asked_again, "Stop asks again, got: {text}");
    click_label(pid, "confirmstop");
    let stopped = wait_until(Duration::from_secs(6), || {
        api_log_has(&api.log, "POST", "/v1/servers/41/actions/poweroff")
    });
    assert!(stopped, "confirmed Stop sends poweroff");

    click_label(pid, "resetserver");
    let reset_asked = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("resetthisserver")
    });
    assert!(reset_asked, "Reset asks first, got: {text}");
    assert!(
        !api_log_has(&api.log, "POST", "/v1/servers/41/actions/reset"),
        "Reset does not run before confirmation"
    );
    click_label(pid, "confirmreset");
    let reset = wait_until(Duration::from_secs(6), || {
        api_log_has(&api.log, "POST", "/v1/servers/41/actions/reset")
    });
    assert!(reset, "confirmed Reset sends reset");

    click_label(pid, "shutdownserver");
    let shutdown = wait_until(Duration::from_secs(6), || {
        api_log_has(&api.log, "POST", "/v1/servers/41/actions/shutdown")
    });
    assert!(shutdown, "Shutdown sends shutdown");

    click_label(pid, "rebootserver");
    let reboot = wait_until(Duration::from_secs(6), || {
        api_log_has(&api.log, "POST", "/v1/servers/41/actions/reboot")
    });
    assert!(reboot, "Reboot sends reboot");
}

#[test]
fn a_hetzner_token_is_encrypted_when_a_master_key_is_present() {
    let home = IsolatedHome::new();
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in(&log);
    let app = start_app_with_env(
        home,
        &[
            ("NOSUCKSHELL_HETZNER_API", api.url.as_str()),
            ("NOSUCKSHELL_MASTER_KEY", "nss-test-master-key"),
        ],
    );
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    click_label(pid, "addproject");
    let form_open = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("projectname") && text.contains("save")
    });
    assert!(form_open, "the add-project form is shown, got: {text}");
    click_last_label(pid, "projectname");
    type_text("Laboratory");
    click_last_label(pid, "apitoken");
    type_text("nss-test-token-alpha");
    click_label(pid, "save");

    let saved = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("laboratory") && text.contains("webone")
    });
    assert!(
        saved,
        "the encrypted project can still list servers, got: {text}"
    );
    assert!(
        !text.contains("nsstesttokenalpha"),
        "the stored token is not shown, got: {text}"
    );
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        !stored.contains("nss-test-token-alpha"),
        "the token is not stored in plain text when a master key is present"
    );
    assert!(stored.contains("Laboratory"), "the project name is stored");
    assert!(
        !app.home.next_dir().join("nosuckshell.master.key").exists()
            && !app.home.path().join(".ssh/nosuckshell.master.key").exists(),
        "saving a token does not invent a master key"
    );
}

#[test]
fn a_hetzner_token_is_encrypted_with_the_ssh_directory_master_key() {
    let home = IsolatedHome::new();
    let ssh_dir = home.path().join(".ssh");
    fs::create_dir_all(&ssh_dir).expect("ssh directory");
    let key_path = ssh_dir.join("nosuckshell.master.key");
    fs::write(&key_path, "nss-test-master-key\n").expect("ssh directory master key");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    add_hetzner_project(pid, "Laboratory", "nss-test-token-alpha");

    let saved = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("laboratory") && text.contains("webone")
    });
    assert!(
        saved,
        "the encrypted project can still list servers, got: {text}"
    );
    assert!(
        !text.contains("nsstesttokenalpha"),
        "the stored token is not shown, got: {text}"
    );
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        !stored.contains("nss-test-token-alpha"),
        "the token is not stored in plain text when the SSH directory master key is present"
    );
    assert!(stored.contains("Laboratory"), "the project name is stored");
    assert_eq!(
        fs::read_to_string(&key_path).unwrap(),
        "nss-test-master-key\n",
        "reading the SSH directory master key leaves that file unchanged"
    );
    assert!(
        !app.home.next_dir().join("nosuckshell.master.key").exists(),
        "saving a token does not copy or invent a master key"
    );
}

#[test]
fn a_missing_master_key_does_not_invent_a_key_and_asks_for_the_token_again() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next data directory");
    fs::write(
        home.next_dir().join("hetzner.json"),
        r#"{
  "active_project_id": "project-1",
  "projects": [
    {
      "id": "project-1",
      "name": "Laboratory",
      "api_token_encrypted": {
        "ciphertext": "not-a-real-token",
        "salt": "c2FsdA==",
        "nonce": "bm9uY2U="
      }
    }
  ]
}"#,
    )
    .expect("seed encrypted project");
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in(&log);
    let app = start_app_with_env(home, &[("NOSUCKSHELL_HETZNER_API", api.url.as_str())]);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);
    let asked = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("laboratory") && text.contains("apitoken")
    });
    assert!(
        asked,
        "a missing master key asks for the API token again, got: {text}"
    );
    assert!(
        !text.contains("webone"),
        "the project is not used without its token, got: {text}"
    );
    let seen = fs::read_to_string(&api.log).unwrap_or_default();
    assert!(
        !seen.contains("nss-test-token-alpha"),
        "no API call is made with a guessed token"
    );
    assert!(
        !app.home.next_dir().join("nosuckshell.master.key").exists()
            && !app.home.path().join(".ssh/nosuckshell.master.key").exists(),
        "a missing master key is not replaced with a new one"
    );
    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    assert!(
        stored.contains("api_token_encrypted"),
        "the encrypted token is left in place"
    );
}

#[test]
fn hetzner_api_calls_use_the_http_timeout() {
    let home = IsolatedHome::new();
    seed_laboratory(&home);
    fs::write(
        home.next_dir().join("preferences.json"),
        r#"{"httpRequestTimeoutSecs":5}"#,
    )
    .expect("preferences");
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in_with_options(&log, None, 20.0);

    let app = start_app_with_env(home, &[("NOSUCKSHELL_HETZNER_API", api.url.as_str())]);
    let pid = app.child.id();
    wait_for_window(pid);
    let started = Instant::now();
    let _ = open_hetzner_cloud(pid);
    let mut text = String::new();
    let timed_out = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains("couldnotbeloaded")
    });
    assert!(
        timed_out,
        "a slow Hetzner API call stops at the HTTP timeout, got: {text}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "the HTTP timeout is the stored timeout, not a longer wait"
    );
    assert!(
        !text.contains("webone"),
        "a timed-out inventory does not show servers, got: {text}"
    );
}

#[test]
fn hetzner_api_calls_do_not_use_an_http_proxy() {
    let home = IsolatedHome::new();
    seed_laboratory(&home);
    let log = home.path().join("hetzner-api.log");
    let api = start_api_stand_in(&log);

    let app = start_app_with_env(
        home,
        &[
            ("NOSUCKSHELL_HETZNER_API", api.url.as_str()),
            ("HTTP_PROXY", "http://127.0.0.1:9"),
            ("HTTPS_PROXY", "http://127.0.0.1:9"),
            ("ALL_PROXY", "http://127.0.0.1:9"),
            ("http_proxy", "http://127.0.0.1:9"),
            ("https_proxy", "http://127.0.0.1:9"),
            ("all_proxy", "http://127.0.0.1:9"),
        ],
    );
    let pid = app.child.id();
    wait_for_window(pid);
    let _ = open_hetzner_cloud(pid);
    let mut text = String::new();
    let loaded = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webone")
    });
    assert!(
        loaded,
        "Hetzner API calls ignore the HTTP proxy, got: {text}"
    );
    let seen = fs::read_to_string(&api.log).unwrap_or_default();
    assert!(
        seen.contains("nss-test-token-alpha"),
        "the stand-in received the API call directly"
    );
}

fn add_hetzner_project(pid: u32, name: &str, token: &str) {
    click_label(pid, "addproject");
    let mut text = String::new();
    let form_open = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("projectname") && text.contains("save")
    });
    assert!(form_open, "the add-project form is shown, got: {text}");
    click_last_label(pid, "projectname");
    type_text(name);
    click_last_label(pid, "apitoken");
    type_text(token);
    click_label(pid, "save");
    let saved = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains(&name.to_lowercase())
    });
    assert!(saved, "the added project {name} is shown, got: {text}");
}

#[test]
fn removing_a_hetzner_project_and_adding_another_keeps_the_remaining_projects_apart() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    let mut text = open_hetzner_cloud(pid);

    add_hetzner_project(pid, "Laboratory", "nss-test-token-alpha");
    add_hetzner_project(pid, "Workshop", "nss-test-token-beta");
    let both = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("laboratory") && text.contains("workshop")
    });
    assert!(both, "both projects are shown, got: {text}");

    click_label(pid, "removeproject");
    let asked = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("confirmremove")
    });
    assert!(asked, "removing a project asks first, got: {text}");
    click_label(pid, "confirmremove");
    let removed = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        !text.contains("laboratory") && text.contains("workshop")
    });
    assert!(removed, "the confirmed project is removed, got: {text}");

    add_hetzner_project(pid, "Harbor", "nss-test-token-gamma");
    let kept = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("workshop") && text.contains("harbor") && !text.contains("laboratory")
    });
    assert!(
        kept,
        "the remaining project and the new project are both shown, got: {text}"
    );

    let stored =
        fs::read_to_string(app.home.next_dir().join("hetzner.json")).expect("hetzner file");
    let parsed: serde_json::Value = serde_json::from_str(&stored).expect("hetzner json");
    let projects = parsed
        .get("projects")
        .and_then(|value| value.as_array())
        .expect("stored projects");
    assert_eq!(projects.len(), 2, "two projects remain stored");
    let ids: Vec<&str> = projects
        .iter()
        .filter_map(|project| project.get("id").and_then(|value| value.as_str()))
        .collect();
    assert_eq!(ids.len(), 2, "each remaining project has an id");
    assert_ne!(ids[0], ids[1], "remaining projects keep distinct ids");

    let workshop_ready = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("otherbox")
    });
    assert!(
        workshop_ready,
        "the remaining project still lists its own servers, got: {text}"
    );
    assert!(
        !text.contains("thirdbox"),
        "the remaining project does not use the new project's token, got: {text}"
    );

    click_label(pid, "usethisproject");
    let harbor_ready = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("thirdbox") && !text.contains("otherbox")
    });
    assert!(
        harbor_ready,
        "the new project lists its own servers with its own token, got: {text}"
    );
}
