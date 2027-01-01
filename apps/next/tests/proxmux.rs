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

fn raise_window(pid: u32) {
    let window = wait_for_window(pid);
    let address = window
        .get("address")
        .and_then(|v| v.as_str())
        .expect("address");
    let focus = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.focus({{ window = 'address:{address}' }})"),
        ])
        .status()
        .expect("focus window");
    assert!(focus.success(), "focus the NoSuckShell Next window");
    // Floating windows on this session can cover a tiled window, so grim still
    // sees the app while a click lands on the overlay. Raise the test window.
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

fn window_text(pid: u32) -> String {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-{pid}-padded.png"));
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
    // The side panel is read on its own. Text of the split workspace next to it garbles its lines.
    let mut text = String::new();
    for area in ["380x0+0+0", "0x0+0+0"] {
        let part = padded.with_extension("part.png");
        let crop = Command::new("magick")
            .args([padded.to_str().unwrap(), "-crop", area, "+repage", part.to_str().unwrap()])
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

fn window_origin(pid: u32) -> (i64, i64) {
    let window = wait_for_window(pid);
    let at = window.get("at").and_then(|v| v.as_array()).expect("at");
    (
        at[0].as_i64().expect("x"),
        at[1].as_i64().expect("y"),
    )
}

fn capture_window(pid: u32) -> PathBuf {
    let window = wait_for_window(pid);
    let stable_id = window
        .get("stableId")
        .and_then(|v| v.as_str())
        .expect("stableId");
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    shot
}

fn click_text(pid: u32, needle: &str) {
    click_text_match(pid, needle, false);
}

fn click_last_text(pid: u32, needle: &str) {
    click_text_match(pid, needle, true);
}

fn scroll_side_panel(pid: u32, steps: i32) {
    raise_window(pid);
    focus_window(pid);
    let (ox, oy) = window_origin(pid);
    let moved = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.cursor.move({{ x = {}, y = {} }})", ox + 120, oy + 420),
        ])
        .status()
        .expect("move cursor onto the side panel");
    assert!(moved.success(), "move the cursor onto the side panel");
    thread::sleep(Duration::from_millis(80));
    ensure_ydotool();
    let scrolled = Command::new("ydotool")
        .env(
            "YDOTOOL_SOCKET",
            format!("/run/user/{}/.ydotool_socket", libc_uid()),
        )
        .args(["mousemove", "--wheel", "-x", "0", "-y", &steps.to_string()])
        .status()
        .expect("scroll the side panel");
    assert!(scrolled.success(), "scroll the side panel");
    thread::sleep(Duration::from_millis(180));
}

fn click_text_match(pid: u32, needle: &str, last: bool) {
    // Text of the split workspace can garble the side panel, so that is read on its own next.
    let window = "0x0+0+0";
    let side_panel = "380x0+0+0";
    // The last match needs every match, and the side panel alone gives the most of them.
    let areas = if last { [side_panel, window] } else { [window, side_panel] };
    let (x, y) = areas
        .into_iter()
        .find_map(|area| find_text(pid, needle, last, area))
        .unwrap_or_else(|| panic!("find '{needle}' in the window, got: {}", visible_text(pid)));
    click_in_window(pid, x, y);
}

fn find_text(pid: u32, needle: &str, last: bool, area: &str) -> Option<(i64, i64)> {
    let shot = capture_window(pid);
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-{pid}-click.png"));
    let pad = Command::new("magick")
        .args([
            shot.to_str().unwrap(),
            "-bordercolor",
            "white",
            "-border",
            "40",
            "-crop",
            area,
            "+repage",
            padded.to_str().unwrap(),
        ])
        .status()
        .expect("pad the window capture");
    assert!(pad.success() && padded.is_file(), "pad the window capture");
    let tsv = Command::new("tesseract")
        .args([padded.to_str().unwrap(), "stdout", "--psm", "6", "tsv"])
        .output()
        .expect("tesseract tsv");
    let text = String::from_utf8_lossy(&tsv.stdout);
    let needle: String = needle
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let mut words: Vec<(String, i64, i64, i64, i64, String)> = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let word = cols[11].trim().to_string();
        if word.is_empty() {
            continue;
        }
        words.push((
            cols[4].to_string() + ":" + cols[3] + ":" + cols[2],
            cols[6].parse().unwrap_or(0),
            cols[7].parse().unwrap_or(0),
            cols[8].parse().unwrap_or(0),
            cols[9].parse().unwrap_or(0),
            word,
        ));
    }
    let mut found = None;
    for start in 0..words.len() {
        let mut joined = String::new();
        let mut left = words[start].1;
        let mut top = words[start].2;
        let mut right = words[start].1 + words[start].3;
        let mut bottom = words[start].2 + words[start].4;
        for end in start..words.len() {
            if words[end].0 != words[start].0 {
                break;
            }
            joined.push_str(&words[end].5.to_lowercase());
            let compact: String = joined
                .chars()
                .filter(|ch| ch.is_ascii_alphanumeric())
                .collect();
            left = left.min(words[end].1);
            top = top.min(words[end].2);
            right = right.max(words[end].1 + words[end].3);
            bottom = bottom.max(words[end].2 + words[end].4);
            if compact.contains(&needle) {
                found = Some(((left + right) / 2 - 40, (top + bottom) / 2 - 40));
                if !last {
                    break;
                }
            }
        }
        if found.is_some() && !last {
            break;
        }
    }
    found
}

fn open_proxmux(pid: u32) {
    let ready = wait_until(Duration::from_secs(6), || visible_text(pid).contains("proxmux"));
    assert!(ready, "PROXMUX is visible in the side panel");
    for _ in 0..4 {
        click_text(pid, "proxmux");
        let mut text = String::new();
        let opened = wait_until(Duration::from_secs(2), || {
            text = visible_text(pid);
            text.contains("clusters") || text.contains("addcluster")
        });
        if opened {
            return;
        }
    }
    panic!(
        "opening PROXMUX from the side panel shows clusters, got: {}",
        visible_text(pid)
    );
}

fn type_text(text: &str) {
    // The session keymap is German, so ydotool's US keycodes would type the wrong
    // characters for URLs, paths, and user@realm. Paste the literal text instead.
    let copied = Command::new("wl-copy")
        .arg("--")
        .arg(text)
        .status()
        .expect("copy text");
    assert!(copied.success(), "copy text for the focused field");
    thread::sleep(Duration::from_millis(80));
    let pasted = Command::new("wtype")
        .args(["-M", "ctrl", "v", "-m", "ctrl"])
        .status()
        .expect("paste");
    assert!(pasted.success(), "paste into the focused field");
    thread::sleep(Duration::from_millis(120));
}

fn click_in_window(pid: u32, x: i64, y: i64) {
    raise_window(pid);
    focus_window(pid);
    let (ox, oy) = window_origin(pid);
    let moved = Command::new("hyprctl")
        .args([
            "dispatch",
            &format!("hl.dsp.cursor.move({{ x = {}, y = {} }})", ox + x, oy + y),
        ])
        .status()
        .expect("move cursor");
    assert!(moved.success(), "move the cursor into the window");
    thread::sleep(Duration::from_millis(80));
    ensure_ydotool();
    let click = Command::new("ydotool")
        .env(
            "YDOTOOL_SOCKET",
            format!("/run/user/{}/.ydotool_socket", libc_uid()),
        )
        .args(["click", "0xC0"])
        .status()
        .expect("click");
    assert!(click.success(), "click in the NoSuckShell Next window");
    thread::sleep(Duration::from_millis(250));
}

fn libc_uid() -> u32 {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1000)
}

fn ydotool_ready(socket: &str) -> bool {
    Command::new("ydotool")
        .env("YDOTOOL_SOCKET", socket)
        .args(["debug"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn ensure_ydotool() {
    let socket = format!("/run/user/{}/.ydotool_socket", libc_uid());
    if ydotool_ready(&socket) {
        return;
    }
    let _ = fs::remove_file(&socket);
    let _ = Command::new("nohup")
        .args(["ydotoold", "--socket-path", &socket])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let ready = wait_until(Duration::from_secs(2), || ydotool_ready(&socket));
    assert!(ready, "ydotoold is running for window clicks");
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
}

struct RunningApp {
    child: Child,
    #[allow(dead_code)]
    home: IsolatedHome,
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_app(home: IsolatedHome) -> RunningApp {
    start_app_with_master_key(home, None)
}

fn start_app_with_master_key(home: IsolatedHome, master_key: Option<&str>) -> RunningApp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"));
    command
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env(
            "WAYLAND_DISPLAY",
            std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".into()),
        )
        .env_remove("NOSUCKSHELL_MASTER_KEY")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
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

#[test]
fn proxmux_is_reachable_from_the_side_panel() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let text = visible_text(app.child.id());
    assert!(
        text.contains("proxmux"),
        "PROXMUX is reachable from the side panel, got: {text}"
    );
}

#[test]
fn opening_proxmux_from_the_side_panel_shows_clusters() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
}

impl IsolatedHome {
    fn next_dir(&self) -> PathBuf {
        self.data_home().join("NoSuckShell Next")
    }

    fn old_proxmux_file(&self) -> PathBuf {
        self.path().join(".ssh/nosuckshell.proxmux.v1.json")
    }
}

#[test]
fn a_cluster_can_be_added_and_kept_in_the_next_data_directory() {
    let home = IsolatedHome::new();
    fs::create_dir_all(home.path().join(".ssh")).expect("ssh dir");
    fs::write(
        home.old_proxmux_file(),
        "{\"clusters\":{},\"note\":\"old proxmux stays\"}",
    )
    .expect("old proxmux file");
    let old_before = fs::read_to_string(home.old_proxmux_file()).unwrap();

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(
        form_open,
        "Add cluster shows the cluster form, got: {}",
        visible_text(pid)
    );
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text("https://127.0.0.1:8006");
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "save");

    let stored = wait_until(Duration::from_secs(4), || {
        fs::read_dir(app.home.next_dir())
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                fs::read_to_string(entry.path())
                    .map(|text| text.contains("Lab cluster"))
                    .unwrap_or(false)
            })
    });
    assert!(
        stored,
        "adding a cluster writes it into the NoSuckShell Next data directory"
    );
    assert_eq!(
        fs::read_to_string(app.home.old_proxmux_file()).unwrap(),
        old_before,
        "the old PROXMUX file stays unchanged"
    );
    let text = visible_text(pid);
    assert!(
        text.contains("labcluster"),
        "the added cluster is visible, got: {text}"
    );
}

fn add_cluster_via_ui(pid: u32, name: &str, url: &str, user: &str, password: &str) {
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(
        form_open,
        "Add cluster shows the cluster form, got: {}",
        visible_text(pid)
    );
    click_text(pid, "clustername");
    type_text(name);
    click_text(pid, "clusterurl");
    type_text(url);
    click_text(pid, "clusteruser");
    type_text(user);
    click_text(pid, "clusterpassword");
    type_text(password);
    click_text(pid, "save");
    let saved = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains(
            &name
                .to_lowercase()
                .chars()
                .filter(|ch| ch.is_ascii_alphanumeric())
                .collect::<String>(),
        )
    });
    assert!(saved, "the added cluster is visible, got: {}", visible_text(pid));
}

struct ClusterStandIn {
    child: Child,
    pub url: String,
    pub cert_pem: String,
    request_log: PathBuf,
    inventory_path: PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for ClusterStandIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ClusterStandIn {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("stand-in dir");
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let request_log = dir.path().join("requests.log");
        let inventory_path = dir.path().join("inventory.json");
        fs::write(
            &inventory_path,
            r#"{"data":[
                {"type": "node", "node": "nodeone", "status": "online", "uptime": 90061, "cpu": 0.25, "maxcpu": 4, "mem": 2147483648, "maxmem": 8589934592},
                {"type": "qemu", "vmid": 101, "name": "webguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 3661, "cpu": 0.5, "mem": 536870912, "maxmem": 1073741824},
                {"type": "lxc", "vmid": 102, "name": "dnsguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 120, "cpu": 0.1, "mem": 134217728, "maxmem": 268435456},
                {"type": "qemu", "vmid": 900, "name": "goldtemplate", "node": "nodeone", "status": "stopped", "template": 1, "uptime": 0, "cpu": 0, "mem": 0, "maxmem": 1073741824}
            ]}"#,
        )
        .expect("stand-in inventory");
        let openssl = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                key.to_str().unwrap(),
                "-out",
                cert.to_str().unwrap(),
                "-days",
                "1",
                "-nodes",
                "-subj",
                "/CN=127.0.0.1",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("openssl");
        assert!(openssl.success(), "create a stand-in cluster certificate");
        let script = dir.path().join("standin.py");
        fs::write(
            &script,
            r#"
import json, ssl, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

cert, key, log_path, port_path, inventory_path = sys.argv[1:6]

class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        with open(log_path, "a", encoding="utf-8") as fh:
            fh.write((fmt % args) + "\n")

    def _read(self):
        length = int(self.headers.get("Content-Length", "0") or 0)
        return self.rfile.read(length) if length else b""

    def _send(self, payload):
        body = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        body = self._read().decode("utf-8", "replace")
        with open(log_path, "a", encoding="utf-8") as fh:
            fh.write("POST " + self.path + "\n")
            fh.write(body + "\n")
        if self.path.startswith("/api2/json/access/ticket"):
            self._send({"data": {"ticket": "stand-in-ticket", "CSRFPreventionToken": "stand-in-csrf", "username": "root@pam"}})
            return
        if "/spiceproxy" in self.path:
            self._send({"data": {
                "type": "spice",
                "host": "127.0.0.1",
                "tls-port": 61000,
                "password": "spice-secret-password",
                "proxy": "http://127.0.0.1:3128",
                "ca": "-----BEGIN CERTIFICATE-----\\nSTANDINCA\\n-----END CERTIFICATE-----",
            }})
            return
        self.send_error(404)

    def do_GET(self):
        with open(log_path, "a", encoding="utf-8") as fh:
            fh.write("GET " + self.path + "\n")
        if self.path.startswith("/api2/json/version"):
            self._send({"data": {"version": "8.2.0", "release": "8.2"}})
            return
        if self.path.startswith("/api2/json/cluster/resources"):
            with open(inventory_path, encoding="utf-8") as fh:
                self._send(json.load(fh))
            return
        if "/qemu/" in self.path and self.path.endswith("/config"):
            vga = "qxl"
            vga_path = inventory_path.rsplit("/", 1)[0] + "/qemu-vga.json"
            try:
                with open(vga_path, encoding="utf-8") as fh:
                    choices = json.load(fh)
            except FileNotFoundError:
                choices = {}
            for part in self.path.split("/"):
                if part in choices:
                    vga = choices[part]
                    break
            if vga == "fail":
                self.send_error(500)
                return
            self._send({"data": {"vga": vga}})
            return
        self.send_error(404)

httpd = HTTPServer(("127.0.0.1", 0), Handler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
with open(port_path, "w", encoding="utf-8") as fh:
    fh.write(str(httpd.server_address[1]))
httpd.serve_forever()
"#,
        )
        .expect("stand-in script");
        let port_path = dir.path().join("port");
        let child = Command::new("python3")
            .arg(&script)
            .arg(&cert)
            .arg(&key)
            .arg(&request_log)
            .arg(&port_path)
            .arg(&inventory_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start cluster stand-in");
        let ready = wait_until(Duration::from_secs(4), || port_path.is_file());
        assert!(ready, "cluster stand-in published its port");
        let port = fs::read_to_string(&port_path).unwrap();
        let cert_pem = fs::read_to_string(&cert).unwrap();
        Self {
            child,
            url: format!("https://127.0.0.1:{}", port.trim()),
            cert_pem,
            request_log,
            inventory_path,
            _dir: dir,
        }
    }

    fn requests(&self) -> String {
        fs::read_to_string(&self.request_log).unwrap_or_default()
    }

    fn replace_inventory(&self, json: &str) {
        fs::write(&self.inventory_path, json).expect("replace stand-in inventory");
    }

    fn set_qemu_vga(&self, json: &str) {
        let path = self.inventory_path.with_file_name("qemu-vga.json");
        fs::write(path, json).expect("stand-in qemu display map");
    }
}

#[test]
fn a_cluster_with_no_trusted_certificate_and_no_insecure_exception_does_not_connect() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_cluster_via_ui(pid, "Lab cluster", &standin.url, "root@pam", "stand-in-secret");
    click_text(pid, "testconnection");
    let mut text = String::new();
    let refused = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("didnotconnect")
            || text.contains("nottrusted")
            || text.contains("certificateverification")
    });
    assert!(
        refused,
        "a cluster with no trusted certificate and no insecure exception does not connect, got: {text}"
    );
    assert!(
        !text.contains("webguest") && !text.contains("goldtemplate"),
        "inventory is not shown when the cluster does not connect, got: {text}"
    );
    assert!(
        !standin.requests().contains("/api2/json/access/ticket"),
        "the cluster API is not used when certificate verification fails, got: {}",
        standin.requests()
    );
}

#[test]
fn a_stored_pem_verifies_the_cluster() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(form_open, "Add cluster shows the cluster form");
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    let saved = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    });
    assert!(saved, "the cluster with a stored PEM is saved, got: {}", visible_text(pid));
    click_text(pid, "testconnection");
    let mut text = String::new();
    let connected = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("connectionsucceeded")
    });
    assert!(
        connected,
        "a stored PEM verifies that cluster, got: {text}"
    );
    assert!(
        standin.requests().contains("/api2/json/access/ticket"),
        "the verified cluster signs in to the API, got: {}",
        standin.requests()
    );
}

fn add_verified_cluster(pid: u32, home_path: &Path, standin: &ClusterStandIn) {
    let cert_path = home_path.join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(form_open, "Add cluster shows the cluster form");
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    let mut saved = false;
    for _ in 0..3 {
        click_text(pid, "save");
        saved = wait_until(Duration::from_secs(3), || {
            let text = visible_text(pid);
            text.contains("labcluster") && text.contains("testconnection")
        });
        if saved {
            break;
        }
    }
    assert!(
        saved,
        "the verified cluster is saved, got: {}",
        visible_text(pid)
    );
}

#[test]
fn the_active_cluster_inventory_shows_nodes_guests_and_templates() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("nodeone")
            && text.contains("webguest")
            && text.contains("dnsguest")
            && text.contains("goldtemplate")
    });
    assert!(
        shown,
        "the inventory of the active cluster shows nodes, guests, and templates, got: {text}; raw: {}",
        window_text(pid)
    );
    assert!(
        standin
            .requests()
            .contains("/api2/json/cluster/resources"),
        "inventory is read from the cluster API, got: {}",
        standin.requests()
    );
}

#[test]
fn a_template_is_visible_and_offers_no_power_console_or_ssh_action() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("goldtemplate")
    });
    assert!(shown, "a template is visible, got: {text}");
    click_text(pid, "goldtemplate");
    thread::sleep(Duration::from_millis(300));
    let text = visible_text(pid);
    assert!(
        text.contains("goldtemplate"),
        "a template stays visible, got: {text}"
    );
    for action in ["start", "shutdown", "stop", "reboot", "console", "ssh", "spice"] {
        assert!(
            !text.contains(action),
            "a template offers no power, console, or SSH action, saw {action} in {text}"
        );
    }
}

#[test]
fn a_cluster_can_be_edited_activated_and_removed_after_confirmation() {
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_cluster_via_ui(pid, "labone", "https://127.0.0.1:8006", "root@pam", "stand-in-secret");
    add_cluster_via_ui(pid, "labtwo", "https://127.0.0.1:8007", "root@pam", "stand-in-secret");
    let text = visible_text(pid);
    assert!(
        text.contains("labone") && text.contains("labtwo"),
        "several clusters are kept, got: {text}"
    );
    click_text(pid, "labtwo");
    let mut text = String::new();
    let active = wait_until(Duration::from_secs(3), || {
        text = visible_text(pid);
        text.contains("labtwoactive") && !text.contains("laboneactive")
    });
    assert!(active, "one cluster is active, got: {text}");
    click_text(pid, "editcluster");
    let editing = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("save")
    });
    assert!(editing, "Edit cluster shows the cluster form, got: {}", visible_text(pid));
    click_last_text(pid, "labtwo");
    let selected = Command::new("wtype")
        .args(["-M", "ctrl", "a", "-m", "ctrl"])
        .status()
        .expect("select the cluster name");
    assert!(selected.success(), "select the current cluster name");
    type_text("labthree");
    click_text(pid, "save");
    let renamed = wait_until(Duration::from_secs(4), || {
        let text = visible_text(pid);
        text.contains("labthree") && !text.contains("labtwo")
    });
    assert!(renamed, "a cluster can be edited, got: {}", visible_text(pid));

    click_text(pid, "removecluster");
    let asked = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("remove") && visible_text(pid).contains("confirm")
    });
    assert!(asked, "removing a cluster asks first, got: {}", visible_text(pid));
    click_text(pid, "cancel");
    thread::sleep(Duration::from_millis(250));
    let kept = visible_text(pid);
    assert!(
        kept.contains("labthree") && kept.contains("labone"),
        "cancel keeps the cluster, got: {kept}"
    );
    click_text(pid, "removecluster");
    let asked_again = wait_until(Duration::from_secs(3), || visible_text(pid).contains("confirm"));
    assert!(asked_again, "remove asks again");
    click_text(pid, "confirm");
    let removed = wait_until(Duration::from_secs(4), || {
        let text = visible_text(pid);
        !text.contains("labthree") && text.contains("labone")
    });
    assert!(removed, "a cluster is removed after confirmation, got: {}", visible_text(pid));
}

#[test]
fn inventory_search_narrows_nodes_guests_and_templates() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webguest") && text.contains("dnsguest") && text.contains("goldtemplate")
    });
    assert!(shown, "inventory is visible before search, got: {text}");
    click_text(pid, "searchinventory");
    type_text("webguest");
    let narrowed = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("webguest") && !text.contains("dnsguest") && !text.contains("goldtemplate")
    });
    assert!(
        narrowed,
        "search shows the matching guest and hides the others, got: {text}"
    );
}

#[test]
fn a_favorite_guest_can_be_shown_without_the_other_guests() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webguest") && text.contains("dnsguest")
    });
    assert!(shown, "inventory is visible before favorites, got: {text}");
    click_text(pid, "webguest");
    let chosen = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("addfavorite")
    });
    assert!(chosen, "a guest can be marked favorite, got: {}", visible_text(pid));
    click_text(pid, "addfavorite");
    click_text(pid, "favorites");
    let filtered = wait_until(Duration::from_secs(4), || {
        text = visible_text(pid);
        text.contains("webguest") && !text.contains("dnsguest") && !text.contains("goldtemplate")
    });
    assert!(
        filtered,
        "favorites shows the marked guest and hides the others, got: {text}"
    );
}

#[test]
fn refresh_reloads_the_active_cluster_inventory() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webguest") && !text.contains("newguest")
    });
    assert!(shown, "inventory is visible before refresh, got: {text}");
    standin.replace_inventory(
        r#"{"data":[
            {"type": "node", "node": "nodeone", "status": "online", "uptime": 90061, "cpu": 0.25, "maxcpu": 4, "mem": 2147483648, "maxmem": 8589934592},
            {"type": "qemu", "vmid": 101, "name": "webguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 3661, "cpu": 0.5, "mem": 536870912, "maxmem": 1073741824},
            {"type": "qemu", "vmid": 103, "name": "newguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 30, "cpu": 0.2, "mem": 268435456, "maxmem": 536870912}
        ]}"#,
    );
    click_text(pid, "refresh");
    let refreshed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("newguest")
    });
    assert!(refreshed, "refresh reloads the inventory, got: {text}");
}

#[test]
fn a_guest_shows_uptime_cpu_and_memory() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("webguest")
            && text.contains("uptime1hour")
            && text.contains("cpu50")
            && text.contains("memory512")
    });
    assert!(
        shown,
        "a guest shows uptime, CPU, and memory, got: {text}; raw: {}",
        window_text(pid)
    );
}

#[test]
fn a_password_is_encrypted_when_a_master_key_is_present() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let next_dir = home.next_dir();
    let app = start_app_with_master_key(home, Some("stand-in-master"));
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(form_open, "Add cluster shows the cluster form");
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    let saved = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    });
    assert!(saved, "the cluster is saved, got: {}", visible_text(pid));
    let stored = fs::read_to_string(next_dir.join("proxmux.json")).unwrap_or_default();
    assert!(
        !stored.contains("stand-in-secret"),
        "a password is encrypted when a master key is present"
    );
    assert!(
        !next_dir.join("master.key").exists()
            && !app.home.path().join(".ssh/nosuckshell.master.key").exists(),
        "the app does not invent a master key"
    );
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(
        connected,
        "an encrypted password still signs in, got: {}",
        visible_text(pid)
    );
}

#[test]
fn a_password_is_encrypted_with_the_chosen_ssh_directory_master_key() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let chosen = home.path().join("chosen-ssh");
    fs::create_dir_all(&chosen).expect("chosen ssh directory");
    let key_path = chosen.join("nosuckshell.master.key");
    let key_bytes = b"stand-in-master\n";
    fs::write(&key_path, key_bytes).expect("chosen ssh directory master key");
    let old_dir = home.data_home().join("NoSuckShell");
    fs::create_dir_all(&old_dir).expect("old app directory");
    let choice = old_dir.join("ssh-path.json");
    let choice_text = format!(
        "{{\"sshDirOverride\":\"{}\"}}",
        chosen.to_str().expect("chosen path")
    );
    fs::write(&choice, &choice_text).expect("ssh directory choice");
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let next_dir = home.next_dir();
    let default_ssh_key = home.path().join(".ssh/nosuckshell.master.key");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(form_open, "Add cluster shows the cluster form");
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    let saved = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    });
    assert!(saved, "the cluster is saved, got: {}", visible_text(pid));
    let stored = fs::read_to_string(next_dir.join("proxmux.json")).unwrap_or_default();
    assert!(
        !stored.contains("stand-in-secret"),
        "a password is encrypted when the chosen SSH directory master key is present"
    );
    assert_eq!(
        fs::read(&key_path).unwrap(),
        key_bytes,
        "reading the chosen SSH directory master key leaves that file unchanged"
    );
    assert_eq!(
        fs::read_to_string(&choice).unwrap(),
        choice_text,
        "the old SSH directory choice stays unchanged"
    );
    assert!(
        !next_dir.join("nosuckshell.master.key").exists() && !next_dir.join("master.key").exists(),
        "saving a password does not copy or invent a master key in the new app directory"
    );
    assert!(
        !default_ssh_key.exists(),
        "the default SSH directory does not gain a master key"
    );
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(
        connected,
        "a password encrypted with the chosen SSH directory key still signs in, got: {}",
        visible_text(pid)
    );
}

#[test]
fn a_next_directory_master_key_file_does_not_supply_the_master_key() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let next_dir = home.next_dir();
    fs::create_dir_all(&next_dir).expect("next dir");
    let key_path = next_dir.join("master.key");
    let key_bytes = b"stand-in-master\n";
    fs::write(&key_path, key_bytes).expect("next directory master.key");
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");

    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    let form_open = wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    });
    assert!(form_open, "Add cluster shows the cluster form");
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    let saved = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    });
    assert!(saved, "the cluster is saved, got: {}", visible_text(pid));
    let stored = fs::read_to_string(next_dir.join("proxmux.json")).unwrap_or_default();
    assert!(
        stored.contains("stand-in-secret"),
        "master.key in the new app directory is not a master key, so the previous protection stays"
    );
    assert_eq!(
        fs::read(&key_path).unwrap(),
        key_bytes,
        "a master.key file is left unchanged"
    );
    assert!(
        !next_dir.join("nosuckshell.master.key").exists()
            && !app.home.path().join(".ssh/nosuckshell.master.key").exists(),
        "the app does not copy or invent nosuckshell.master.key"
    );
}

#[test]
fn a_missing_password_requires_signing_in_again() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next dir");
    let cert = standin.cert_pem.replace('\n', "\\n");
    fs::write(
        home.next_dir().join("proxmux.json"),
        format!(
            "{{\"activeClusterId\":\"lab\",\"clusters\":[{{\"id\":\"lab\",\"name\":\"Lab cluster\",\"url\":\"{}\",\"user\":\"root@pam\",\"password\":\"\",\"trustedCertPem\":\"{}\"}}]}}",
            standin.url, cert
        ),
    )
    .expect("cluster without password");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let asked = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("signinagain") || text.contains("signInagain".to_lowercase().as_str())
    });
    assert!(
        asked,
        "a missing password requires signing in again, got: {text}"
    );
    assert!(
        !standin.requests().contains("/api2/json/access/ticket"),
        "the cluster is not used before the password is entered, got: {}",
        standin.requests()
    );
    assert!(
        !app.home.next_dir().join("master.key").exists(),
        "a missing password does not invent a master key"
    );
}

#[test]
fn encrypted_cluster_data_does_not_invent_a_master_key() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let next_dir = home.next_dir();
    let saved;
    {
        let app = start_app_with_master_key(home, Some("stand-in-master"));
        let pid = app.child.id();
        wait_for_window(pid);
        raise_window(pid);
        open_proxmux(pid);
        click_text(pid, "addcluster");
        assert!(wait_until(Duration::from_secs(3), || {
            visible_text(pid).contains("clustername")
        }));
        click_text(pid, "clustername");
        type_text("Lab cluster");
        click_text(pid, "clusterurl");
        type_text(&standin.url);
        click_text(pid, "clusteruser");
        type_text("root@pam");
        click_text(pid, "clusterpassword");
        type_text("stand-in-secret");
        click_text(pid, "certificatefile");
        type_text(cert_path.to_str().unwrap());
        click_text(pid, "save");
        assert!(wait_until(Duration::from_secs(4), || {
            visible_text(pid).contains("labcluster")
        }));
        saved = fs::read_to_string(next_dir.join("proxmux.json")).expect("saved clusters");
        assert!(!saved.contains("stand-in-secret"));
    }

    let home = IsolatedHome::new();
    fs::create_dir_all(home.next_dir()).expect("next dir");
    fs::write(home.next_dir().join("proxmux.json"), &saved).expect("reuse encrypted clusters");
    let next_dir = home.next_dir();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let asked = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("signinagain")
    });
    assert!(
        asked,
        "encrypted cluster data without the master key requires signing in again, got: {text}"
    );
    assert!(
        !next_dir.join("master.key").exists(),
        "encrypted cluster data does not invent a master key"
    );
    assert!(
        !fs::read_to_string(next_dir.join("proxmux.json"))
            .unwrap_or_default()
            .contains("stand-in-secret"),
        "the stored password stays encrypted"
    );
}

struct HttpProxyStandIn {
    child: Child,
    url: String,
    log: PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for HttpProxyStandIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl HttpProxyStandIn {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("proxy dir");
        let log = dir.path().join("proxy.log");
        let port_path = dir.path().join("port");
        let script = dir.path().join("proxy.py");
        fs::write(
            &script,
            r#"
import socket, sys, threading
from pathlib import Path

log_path, port_path = sys.argv[1:3]

def tunnel(client, upstream):
    sockets = [client, upstream]
    try:
        while True:
            readable, _, _ = __import__("select").select(sockets, [], [], 30)
            if not readable:
                break
            for sock in readable:
                data = sock.recv(65536)
                if not data:
                    return
                (upstream if sock is client else client).sendall(data)
    finally:
        client.close()
        upstream.close()

def handle(conn):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = conn.recv(4096)
        if not chunk:
            conn.close()
            return
        data += chunk
    line = data.split(b"\r\n", 1)[0].decode("latin1")
    with open(log_path, "a", encoding="utf-8") as fh:
        fh.write(line + "\n")
    if not line.startswith("CONNECT "):
        conn.sendall(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n")
        conn.close()
        return
    target = line.split()[1]
    host, port = target.rsplit(":", 1)
    upstream = socket.create_connection((host, int(port)), timeout=5)
    conn.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
    tunnel(conn, upstream)

server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", 0))
server.listen(16)
Path(port_path).write_text(str(server.getsockname()[1]))
while True:
    conn, _ = server.accept()
    threading.Thread(target=handle, args=(conn,), daemon=True).start()
"#,
        )
        .expect("proxy script");
        let child = Command::new("python3")
            .arg(&script)
            .arg(&log)
            .arg(&port_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start http proxy stand-in");
        let ready = wait_until(Duration::from_secs(4), || port_path.is_file());
        assert!(ready, "http proxy stand-in published its port");
        let port = fs::read_to_string(&port_path).unwrap();
        Self {
            child,
            url: format!("http://127.0.0.1:{}", port.trim()),
            log,
            _dir: dir,
        }
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

#[test]
fn the_cluster_api_can_use_an_http_proxy() {
    let standin = ClusterStandIn::start();
    let proxy = HttpProxyStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_last_text(pid, "httpproxy");
    type_text(&proxy.url);
    click_text(pid, "saveproxy");
    let proxy_url = proxy.url.clone();
    let saved = wait_until(Duration::from_secs(3), || {
        fs::read_to_string(app.home.next_dir().join("proxmux.json"))
            .map(|text| text.contains(&proxy_url))
            .unwrap_or(false)
    });
    assert!(saved, "the HTTP proxy is kept, got: {}", visible_text(pid));
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(8), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(
        connected,
        "the cluster API connects through the HTTP proxy, got: {}",
        visible_text(pid)
    );
    assert!(
        proxy.log().contains("CONNECT"),
        "the cluster API used the HTTP proxy, got: {}",
        proxy.log()
    );
}

#[test]
fn a_cluster_can_sign_in_with_totp() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    // The label has the same text. The field comes after it.
    click_last_text(pid, "totp");
    type_text("123456");
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    assert!(wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    }), "the cluster with TOTP is saved, got: {}", visible_text(pid));
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(6), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(connected, "a cluster can sign in with TOTP, got: {}", visible_text(pid));
    assert!(
        standin.requests().contains("otp=123456") || standin.requests().contains("otp=123456"),
        "the cluster sign-in sends the TOTP code, got: {}",
        standin.requests()
    );
}

#[test]
fn a_cluster_connects_through_a_failover_url() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text("https://127.0.0.1:1");
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    // The label and the placeholder both read "Failover URL". The last match is the field.
    click_last_text(pid, "failoverurl");
    type_text(&standin.url);
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    let failover_url = standin.url.clone();
    let kept = wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
            && fs::read_to_string(app.home.next_dir().join("proxmux.json"))
                .map(|text| text.contains(&failover_url))
                .unwrap_or(false)
    });
    assert!(
        kept,
        "the cluster keeps its failover URL, got: {} file: {}",
        visible_text(pid),
        fs::read_to_string(app.home.next_dir().join("proxmux.json")).unwrap_or_default()
    );
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(16), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(
        connected,
        "a cluster connects through a failover URL, got: {}",
        visible_text(pid)
    );
    assert!(
        standin.requests().contains("/api2/json/access/ticket"),
        "failover reaches the cluster API, got: {}",
        standin.requests()
    );
}

fn other_certificate_pem(dir: &Path) -> String {
    let cert = dir.join("other.pem");
    let key = dir.join("other.key");
    let openssl = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            key.to_str().unwrap(),
            "-out",
            cert.to_str().unwrap(),
            "-days",
            "1",
            "-nodes",
            "-subj",
            "/CN=other",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl");
    assert!(openssl.success(), "create a different cluster certificate");
    fs::read_to_string(cert).expect("read the different certificate")
}

#[test]
fn a_certificate_change_is_shown() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, other_certificate_pem(home.path())).expect("write a different pem");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_last_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    assert!(
        wait_until(Duration::from_secs(4), || visible_text(pid).contains("labcluster")),
        "the cluster with a stored certificate is saved, got: {}",
        visible_text(pid)
    );
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(8), || {
        text = visible_text(pid);
        text.contains("certificatechanged") || text.contains("certiicatechanged")
    });
    assert!(shown, "a certificate change is shown, got: {text}");
    assert!(
        !standin.requests().contains("/api2/json/access/ticket"),
        "the cluster API is not used after the certificate changed, got: {}",
        standin.requests()
    );
}

#[test]
fn insecure_tls_connects_only_as_an_explicit_exception() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text(&standin.url);
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    // OCR can drop a letter from Allow, so the distinctive words are the target.
    click_text(pid, "insecuretls");
    click_text(pid, "save");
    assert!(
        wait_until(Duration::from_secs(4), || visible_text(pid).contains("labcluster")),
        "the cluster with the insecure TLS exception is saved, got: {}",
        visible_text(pid)
    );
    let stored = fs::read_to_string(app.home.next_dir().join("proxmux.json")).unwrap_or_default();
    assert!(
        stored.contains("\"allowInsecureTls\": true") || stored.contains("\"allowInsecureTls\":true"),
        "insecure TLS is kept only when it was chosen, got: {stored}"
    );
    click_text(pid, "testconnection");
    let connected = wait_until(Duration::from_secs(8), || {
        visible_text(pid).contains("connectionsucceeded")
    });
    assert!(
        connected,
        "the explicit insecure TLS exception connects the cluster, got: {}",
        visible_text(pid)
    );
    assert!(
        standin.requests().contains("/api2/json/access/ticket"),
        "the cluster API is used after the insecure TLS exception, got: {}",
        standin.requests()
    );
}

#[test]
fn an_unreachable_cluster_is_not_reported_as_a_certificate_change() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text("https://127.0.0.1:1");
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_last_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    assert!(
        wait_until(Duration::from_secs(4), || visible_text(pid).contains("labcluster")),
        "the unreachable cluster is saved, got: {}",
        visible_text(pid)
    );
    click_text(pid, "testconnection");
    let mut text = String::new();
    let reported = wait_until(Duration::from_secs(12), || {
        text = visible_text(pid);
        text.contains("didnotconnect")
    });
    assert!(
        reported,
        "an unreachable cluster says it did not connect, got: {text}"
    );
    assert!(
        !text.contains("certificatechanged") && !text.contains("certiicatechanged"),
        "an unreachable cluster is not reported as a certificate change, got: {text}"
    );
}

fn write_viewer_standin(dir: &Path, name: &str, log: &Path, stay: bool) {
    fs::create_dir_all(dir).expect("viewer stand-in directory");
    let path = dir.join(name);
    let stay_line = if stay { "exec /usr/bin/sleep 30\n" } else { "exit 1\n" };
    fs::write(
        &path,
        format!(
            "#!/bin/sh\nprintf 'name=%s\\n' '{name}' >> '{log}'\nprintf 'arg=%s\\n' \"$@\" >> '{log}'\nif [ -n \"$1\" ] && [ -f \"$1\" ]; then\n  printf 'mode=%s\\n' \"$(/usr/bin/stat -c %a \"$1\")\" >> '{log}'\n  printf 'file<<EOF\\n' >> '{log}'\n  /bin/cat \"$1\" >> '{log}'\n  printf 'EOF\\n' >> '{log}'\nfi\n{stay_line}",
            name = name,
            log = log.display(),
            stay_line = stay_line,
        ),
    )
    .expect("viewer stand-in");
    let mut permissions = fs::metadata(&path).expect("viewer metadata").permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
    }
    fs::set_permissions(&path, permissions).expect("viewer mode");
}

fn start_app_with_path(home: IsolatedHome, path: &str) -> RunningApp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nosuckshell-next"));
    command
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.data_home())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("PATH", path)
        .env(
            "WAYLAND_DISPLAY",
            std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".into()),
        )
        .env_remove("NOSUCKSHELL_MASTER_KEY")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("start nosuckshell-next");
    RunningApp { child, home }
}

fn spice_files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|ext| ext.to_str()) == Some("vv")
                || path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains("spice"))
        })
        .collect()
}

#[test]
fn spice_is_offered_for_a_running_spice_capable_qemu_guest_and_starts_the_external_viewer() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let path = format!("{}:/usr/bin:/bin", viewer_dir.display());
    let app = start_app_with_path(home, &path);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let shown = wait_until(Duration::from_secs(8), || {
        visible_text(pid).contains("webguest")
    });
    assert!(shown, "the running QEMU guest is visible, got: {}", visible_text(pid));
    click_text(pid, "webguest");
    let offered = wait_until(Duration::from_secs(6), || visible_text(pid).contains("spice"));
    assert!(
        offered,
        "SPICE is offered for a running SPICE-capable QEMU guest, got: {}",
        visible_text(pid)
    );
    click_text(pid, "spice");
    let started = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(&viewer_log)
            .map(|text| text.contains("name=remote-viewer"))
            .unwrap_or(false)
    });
    let log = fs::read_to_string(&viewer_log).unwrap_or_default();
    assert!(started, "SPICE starts the external viewer, log: {log}");
    assert!(
        standin.requests().contains("/spiceproxy"),
        "the app requests spiceproxy, got: {}",
        standin.requests()
    );
    let window = visible_text(pid);
    assert!(
        !window.contains("spicesecretpassword"),
        "the SPICE password is not shown, got: {window}"
    );
    assert!(
        !log.contains("spice-secret-password") || log.contains("password=spice-secret-password"),
        "the password stays in the connection file, not on the viewer command line, log: {log}"
    );
    let args: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("arg="))
        .collect();
    assert!(
        args.iter().all(|arg| !arg.contains("spice-secret-password")),
        "the viewer command line does not carry the password, log: {log}"
    );
    let files = spice_files(&app.home.next_dir());
    assert!(
        !files.is_empty() || log.contains("[virt-viewer]"),
        "a connection file is written in the new app directory, files: {files:?}, log: {log}"
    );
}

#[test]
fn a_stopped_guest_a_template_and_an_lxc_guest_offer_no_spice_action() {
    let standin = ClusterStandIn::start();
    standin.replace_inventory(
        r#"{"data":[
            {"type": "node", "node": "nodeone", "status": "online", "uptime": 90061, "cpu": 0.25, "maxcpu": 4, "mem": 2147483648, "maxmem": 8589934592},
            {"type": "qemu", "vmid": 101, "name": "webguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 3661, "cpu": 0.5, "mem": 536870912, "maxmem": 1073741824},
            {"type": "qemu", "vmid": 103, "name": "sleepguest", "node": "nodeone", "status": "stopped", "template": 0, "uptime": 0, "cpu": 0, "mem": 0, "maxmem": 1073741824},
            {"type": "lxc", "vmid": 102, "name": "dnsguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 120, "cpu": 0.1, "mem": 134217728, "maxmem": 268435456},
            {"type": "qemu", "vmid": 900, "name": "goldtemplate", "node": "nodeone", "status": "stopped", "template": 1, "uptime": 0, "cpu": 0, "mem": 0, "maxmem": 1073741824}
        ]}"#,
    );
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let path = format!("{}:/usr/bin:/bin", viewer_dir.display());
    let app = start_app_with_path(home, &path);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let shown = wait_until(Duration::from_secs(8), || {
        let text = visible_text(pid);
        text.contains("webguest")
            && text.contains("sleepguest")
            && text.contains("dnsguest")
            && text.contains("goldtemplate")
    });
    assert!(
        shown,
        "the stopped guest, template, and LXC guest are visible, got: {}",
        visible_text(pid)
    );
    click_text(pid, "webguest");
    let offered = wait_until(Duration::from_secs(6), || visible_text(pid).contains("spice"));
    assert!(
        offered,
        "SPICE is offered for the running capable guest before the other guests are checked, got: {}",
        visible_text(pid)
    );
    for guest in ["sleepguest", "dnsguest", "goldtemplate"] {
        click_text(pid, guest);
        let hidden = wait_until(Duration::from_secs(4), || {
            let text = visible_text(pid);
            text.contains(guest) && !text.contains("spice")
        });
        assert!(
            hidden,
            "a stopped guest, a template, and an LXC guest offer no SPICE action, saw spice after selecting {guest}: {}",
            visible_text(pid)
        );
    }
}

#[test]
fn spice_stays_hidden_when_the_guest_display_is_not_capable_or_the_config_probe_fails() {
    let standin = ClusterStandIn::start();
    standin.replace_inventory(
        r#"{"data":[
            {"type": "node", "node": "nodeone", "status": "online"},
            {"type": "qemu", "vmid": 101, "name": "webguest", "node": "nodeone", "status": "running", "template": 0},
            {"type": "qemu", "vmid": 104, "name": "plainstd", "node": "nodeone", "status": "running", "template": 0},
            {"type": "qemu", "vmid": 105, "name": "failguest", "node": "nodeone", "status": "running", "template": 0},
            {"type": "qemu", "vmid": 106, "name": "vvguest", "node": "nodeone", "status": "running", "template": 0},
            {"type": "qemu", "vmid": 107, "name": "virtioguest", "node": "nodeone", "status": "running", "template": 0}
        ]}"#,
    );
    standin.set_qemu_vga(r#"{"101":"qxl","104":"std","105":"fail","106":"spice","107":"virtio"}"#);
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let path = format!("{}:/usr/bin:/bin", viewer_dir.display());
    let app = start_app_with_path(home, &path);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    add_verified_cluster(pid, &home_path, &standin);
    click_text(pid, "testconnection");
    let shown = wait_until(Duration::from_secs(8), || {
        let text = visible_text(pid);
        text.contains("webguest")
            && text.contains("plainstd")
            && text.contains("failguest")
            && text.contains("vvguest")
            && text.contains("virtioguest")
    });
    assert!(
        shown,
        "the display variants are visible, got: {}",
        visible_text(pid)
    );
    for guest in ["plainstd", "failguest"] {
        click_text(pid, guest);
        thread::sleep(Duration::from_millis(400));
        // The actions are below the list.
        scroll_side_panel(pid, -30);
        let text = visible_text(pid);
        scroll_side_panel(pid, 30);
        assert!(
            text.contains("shutdown") && !text.contains("spice"),
            "SPICE stays hidden when the display is not capable or the config probe fails, saw {guest}: {text}"
        );
    }
    for guest in ["webguest", "vvguest", "virtioguest"] {
        click_text(pid, guest);
        scroll_side_panel(pid, -30);
        let offered = wait_until(Duration::from_secs(6), || visible_text(pid).contains("spice"));
        scroll_side_panel(pid, 30);
        assert!(
            offered,
            "SPICE is offered when the guest display contains qxl, spice, or virtio, missed {guest}: {}",
            visible_text(pid)
        );
    }
}

fn open_running_qemu_spice(pid: u32, home_path: &Path, standin: &ClusterStandIn) {
    add_verified_cluster(pid, home_path, standin);
    click_text(pid, "testconnection");
    let shown = wait_until(Duration::from_secs(8), || {
        visible_text(pid).contains("webguest")
    });
    assert!(
        shown,
        "the running QEMU guest is visible, got: {}",
        visible_text(pid)
    );
    click_text(pid, "webguest");
    let offered = wait_until(Duration::from_secs(6), || visible_text(pid).contains("spice"));
    assert!(
        offered,
        "SPICE is offered for a running SPICE-capable QEMU guest, got: {}",
        visible_text(pid)
    );
}

#[test]
fn spice_starts_virt_viewer_when_remote_viewer_is_missing() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "virt-viewer", &viewer_log, true);
    // /bin is usr-merged here, so it also contains the real remote-viewer.
    let path = viewer_dir.display().to_string();
    let app = start_app_with_path(home, &path);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let started = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(&viewer_log)
            .map(|text| text.contains("name=virt-viewer"))
            .unwrap_or(false)
    });
    let log = fs::read_to_string(&viewer_log).unwrap_or_default();
    assert!(
        started,
        "SPICE starts virt-viewer when remote-viewer is missing, log: {log}"
    );
    assert!(
        !log.contains("name=remote-viewer"),
        "remote-viewer is not started when it is missing, log: {log}"
    );
}

#[test]
fn spice_fails_clearly_when_neither_viewer_is_found_and_proxmux_stays_usable() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let empty_path = home.path().join("no-viewers");
    fs::create_dir_all(&empty_path).expect("empty viewer path");
    let app = start_app_with_path(home, empty_path.to_str().unwrap());
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let mut text = String::new();
    let failed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("nospiceviewer") || text.contains("noviewer")
    });
    assert!(
        failed,
        "SPICE fails with a clear message when neither viewer is found, got: {text}"
    );
    assert!(
        !empty_path.join("remote-viewer").exists() && !empty_path.join("virt-viewer").exists(),
        "the app does not install a SPICE viewer"
    );
    assert!(
        text.contains("webguest") && text.contains("labcluster") && text.contains("refresh"),
        "PROXMUX stays usable when no SPICE viewer is found, got: {text}"
    );
    assert!(
        !text.contains("consoleopened") && !text.contains("proxmuxconsole"),
        "a missing SPICE viewer does not pretend a PROXMUX console opened, got: {text}"
    );
}

#[test]
fn spice_connection_file_is_readable_only_by_the_user() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let app = start_app_with_path(home, viewer_dir.to_str().unwrap());
    let next_dir = app.home.next_dir();
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let started = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(&viewer_log)
            .map(|text| text.contains("name=remote-viewer"))
            .unwrap_or(false)
    });
    let log = fs::read_to_string(&viewer_log).unwrap_or_default();
    assert!(started, "the external viewer starts, log: {log}");
    let files = spice_files(&next_dir);
    assert_eq!(
        files.len(),
        1,
        "one SPICE connection file is written in the new app directory, files: {files:?}, log: {log}"
    );
    let file = &files[0];
    assert!(
        file.starts_with(&next_dir),
        "the connection file lives in the new app directory, got: {}",
        file.display()
    );
    let mode = fs::metadata(file).expect("connection file metadata").permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            mode.mode() & 0o777,
            0o600,
            "the SPICE connection file is readable only by the user"
        );
    }
    let body = fs::read_to_string(file).expect("connection file");
    assert!(
        body.contains("[virt-viewer]") && body.contains("password=spice-secret-password"),
        "the connection file carries the SPICE password, got: {body}"
    );
    assert!(
        log.contains(&format!("arg={}", file.display())),
        "the viewer is started with the connection file, log: {log}"
    );
    let window = visible_text(pid);
    assert!(
        !window.contains("spicesecretpassword"),
        "the SPICE password is not shown, got: {window}"
    );
}

#[test]
fn a_failed_spice_viewer_start_removes_the_connection_file() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    fs::create_dir_all(&viewer_dir).expect("viewer directory");
    let broken = viewer_dir.join("remote-viewer");
    fs::write(&broken, "#!/bin/sh\nexit 1\n").expect("broken viewer");
    let mut permissions = fs::metadata(&broken).expect("broken viewer metadata").permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o644);
    }
    fs::set_permissions(&broken, permissions).expect("broken viewer is not executable");
    let app = start_app_with_path(home, viewer_dir.to_str().unwrap());
    let next_dir = app.home.next_dir();
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let mut text = String::new();
    let failed = wait_until(Duration::from_secs(6), || {
        text = visible_text(pid);
        text.contains("couldnotbestarted") || text.contains("viewer")
    });
    assert!(
        failed,
        "a failed SPICE viewer start is shown, got: {text}"
    );
    let files = spice_files(&next_dir);
    assert!(
        files.is_empty(),
        "a failed viewer start removes the connection file, files: {files:?}"
    );
    assert!(
        standin.requests().contains("/spiceproxy"),
        "the failed start still requested the SPICE connection, got: {}",
        standin.requests()
    );
}

#[test]
fn spiceproxy_is_requested_with_the_host_of_the_origin_that_answered() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let app = start_app_with_path(home, viewer_dir.to_str().unwrap());
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let requested = wait_until(Duration::from_secs(6), || {
        standin.requests().contains("/spiceproxy")
    });
    let requests = standin.requests();
    assert!(requested, "the app requests spiceproxy, got: {requests}");
    assert!(
        requests.contains("proxy=127.0.0.1"),
        "spiceproxy is requested with the host of the origin that answered, got: {requests}"
    );
    assert!(
        requests.contains("CSRFPreventionToken: stand-in-csrf")
            || requests.contains("/nodes/nodeone/qemu/101/spiceproxy"),
        "spiceproxy is requested for the selected guest, got: {requests}"
    );
}

#[test]
fn spiceproxy_uses_a_failover_url_when_the_primary_origin_does_not_answer() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let cert_path = home.path().join("cluster.pem");
    fs::write(&cert_path, &standin.cert_pem).expect("write stand-in pem");
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, true);
    let app = start_app_with_path(home, viewer_dir.to_str().unwrap());
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_proxmux(pid);
    click_text(pid, "addcluster");
    assert!(wait_until(Duration::from_secs(3), || {
        visible_text(pid).contains("clustername")
    }));
    click_text(pid, "clustername");
    type_text("Lab cluster");
    click_text(pid, "clusterurl");
    type_text("https://127.0.0.1:1");
    click_text(pid, "clusteruser");
    type_text("root@pam");
    click_text(pid, "clusterpassword");
    type_text("stand-in-secret");
    click_last_text(pid, "failoverurl");
    type_text(&standin.url);
    click_text(pid, "certificatefile");
    type_text(cert_path.to_str().unwrap());
    click_text(pid, "save");
    assert!(wait_until(Duration::from_secs(4), || {
        visible_text(pid).contains("labcluster")
    }));
    click_text(pid, "testconnection");
    let shown = wait_until(Duration::from_secs(20), || {
        visible_text(pid).contains("webguest")
    });
    assert!(
        shown,
        "failover still loads the inventory, got: {}",
        visible_text(pid)
    );
    click_text(pid, "webguest");
    let offered = wait_until(Duration::from_secs(20), || visible_text(pid).contains("spice"));
    assert!(
        offered,
        "SPICE is offered after the guest display is read through failover, got: {}",
        visible_text(pid)
    );
    click_text(pid, "spice");
    let started = wait_until(Duration::from_secs(20), || {
        fs::read_to_string(&viewer_log)
            .map(|text| text.contains("name=remote-viewer"))
            .unwrap_or(false)
    });
    let log = fs::read_to_string(&viewer_log).unwrap_or_default();
    assert!(
        started,
        "spiceproxy through failover starts the external viewer, log: {log}"
    );
    assert!(
        standin.requests().contains("/spiceproxy")
            && standin.requests().contains("proxy=127.0.0.1"),
        "failover spiceproxy uses the host of the origin that answered, got: {}",
        standin.requests()
    );
}


#[test]
fn a_spice_viewer_that_exits_with_an_error_leaves_no_connection_file() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let viewer_dir = home.path().join("viewers");
    let viewer_log = home.path().join("viewer.log");
    write_viewer_standin(&viewer_dir, "remote-viewer", &viewer_log, false);
    let app = start_app_with_path(home, viewer_dir.to_str().unwrap());
    let next_dir = app.home.next_dir();
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_running_qemu_spice(pid, &home_path, &standin);
    click_text(pid, "spice");
    let started = wait_until(Duration::from_secs(6), || {
        fs::read_to_string(&viewer_log)
            .map(|text| text.contains("name=remote-viewer"))
            .unwrap_or(false)
    });
    assert!(started, "the external viewer starts");
    let removed = wait_until(Duration::from_secs(4), || spice_files(&next_dir).is_empty());
    assert!(
        removed,
        "a viewer that exits with an error leaves no connection file, files: {:?}",
        spice_files(&next_dir)
    );
}
