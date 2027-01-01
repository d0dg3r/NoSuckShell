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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}.png"));
    let captured = wait_until(Duration::from_secs(4), || {
        Command::new("grim")
            .args(["-T", stable_id, shot.to_str().unwrap()])
            .output()
            .map(|grim| grim.status.success() && shot.is_file())
            .unwrap_or(false)
    });
    assert!(captured, "capture the NoSuckShell Next window");
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}-padded.png"));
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

fn session_text(pid: u32) -> String {
    let shot = capture_window(pid);
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}-session.png"));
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
        .expect("pad the session capture");
    assert!(pad.success() && padded.is_file(), "pad the session capture");
    let readable = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}-session-ocr.png"));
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
        .expect("prepare the session capture for reading");
    assert!(
        boost.success() && readable.is_file(),
        "prepare the session capture for reading"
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
    let shot = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}.png"));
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

fn confirm_stop_visible(pid: u32) -> bool {
    let text = visible_text(pid);
    text.contains("confirmstop") || text.contains("confimstop")
}

fn reveal_confirm_stop(pid: u32) {
    for _ in 0..16 {
        if confirm_stop_visible(pid) {
            return;
        }
        scroll_side_panel(pid);
    }
}

fn click_confirm_stop(pid: u32) {
    if visible_text(pid).contains("confirmstop") {
        click_text(pid, "confirmstop");
    } else {
        click_text(pid, "confimstop");
    }
}

fn reveal_text(pid: u32, needle: &str) {
    for _ in 0..16 {
        if visible_text(pid).contains(needle) {
            return;
        }
        scroll_side_panel(pid);
    }
}

fn scroll_side_panel(pid: u32) {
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
        .args(["mousemove", "--wheel", "-x", "0", "-y", "-4"])
        .status()
        .expect("scroll the side panel");
    assert!(scrolled.success(), "scroll the side panel");
    thread::sleep(Duration::from_millis(180));
}

fn click_text_match(pid: u32, needle: &str, last: bool) {
    // Text of the split workspace can garble the side panel, so that is read on its own next.
    let (x, y) = ["0x0+0+0", "380x0+0+0"]
        .into_iter()
        .find_map(|area| find_text(pid, needle, last, area))
        .unwrap_or_else(|| panic!("find '{needle}' in the window, got: {}", visible_text(pid)));
    click_in_window(pid, x, y);
}

fn find_text(pid: u32, needle: &str, last: bool, area: &str) -> Option<(i64, i64)> {
    let shot = capture_window(pid);
    let padded = std::env::temp_dir().join(format!("nosuckshell-next-proxmux-actions-{pid}-click.png"));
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
            let own: String = words[end].5
                .to_lowercase()
                .chars()
                .filter(|ch| ch.is_ascii_alphanumeric())
                .collect();
            if own.contains(&needle) || compact.contains(&needle) {
                let x = if own.contains(&needle) {
                    (words[end].1 + words[end].1 + words[end].3) / 2 - 40
                } else {
                    (left + right) / 2 - 40
                };
                let y = if own.contains(&needle) {
                    (words[end].2 + words[end].2 + words[end].4) / 2 - 40
                } else {
                    (top + bottom) / 2 - 40
                };
                found = Some((x, y));
                if own.contains(&needle) && !last {
                    break;
                }
                if !last && !own.contains(&needle) {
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
    assert!(moved.success(), "move the cursor onto the window");
    thread::sleep(Duration::from_millis(80));
    ensure_ydotool();
    let clicked = Command::new("ydotool")
        .env(
            "YDOTOOL_SOCKET",
            format!("/run/user/{}/.ydotool_socket", libc_uid()),
        )
        .args(["click", "0xC0"])
        .status()
        .expect("ydotool click");
    assert!(clicked.success(), "click in the window");
    thread::sleep(Duration::from_millis(200));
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
        .env("YDOTOOL_SOCKET", &socket)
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
        fs::create_dir_all(root.path().join(".ssh")).expect("ssh home");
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
    start_app_with_path(home, None)
}

fn start_app_with_path(home: IsolatedHome, path: Option<&str>) -> RunningApp {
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
        .env_remove("DISPLAY")
        .env_remove("NOSUCKSHELL_MASTER_KEY")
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
        thread::sleep(Duration::from_millis(120));
    }
    false
}

struct ClusterStandIn {
    child: Child,
    pub url: String,
    pub cert_pem: String,
    request_log: PathBuf,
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
        fs::write(&script, STANDIN).expect("stand-in script");
        let port_path = dir.path().join("port");
        let child = Command::new("python3")
            .arg(&script)
            .arg(&cert)
            .arg(&key)
            .arg(&request_log)
            .arg(&port_path)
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
            _dir: dir,
        }
    }

    fn requests(&self) -> String {
        fs::read_to_string(&self.request_log).unwrap_or_default()
    }
}

const STANDIN: &str = r#"
import base64, hashlib, json, ssl, struct, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

cert, key, log_path, port_path = sys.argv[1:5]

INVENTORY = {"data": [
    {"type": "node", "node": "nodeone", "status": "online", "uptime": 90061, "cpu": 0.25, "maxcpu": 4, "mem": 2147483648, "maxmem": 8589934592},
    {"type": "qemu", "vmid": 101, "name": "webguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 3661, "cpu": 0.5, "mem": 536870912, "maxmem": 1073741824},
    {"type": "lxc", "vmid": 102, "name": "dnsguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 120, "cpu": 0.1, "mem": 134217728, "maxmem": 268435456},
    {"type": "qemu", "vmid": 104, "name": "quietguest", "node": "nodeone", "status": "running", "template": 0, "uptime": 40, "cpu": 0.1, "mem": 134217728, "maxmem": 268435456},
    {"type": "qemu", "vmid": 105, "name": "faraway", "node": "nodeone", "status": "running", "template": 0, "uptime": 40, "cpu": 0.1, "mem": 134217728, "maxmem": 268435456},
    {"type": "qemu", "vmid": 900, "name": "goldtemplate", "node": "nodeone", "status": "stopped", "template": 1, "uptime": 0, "cpu": 0, "mem": 0, "maxmem": 1073741824},
]}

def log(line):
    with open(log_path, "a", encoding="utf-8") as fh:
        fh.write(line + "\n")

def ws_accept(key):
    guid = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
    return base64.b64encode(hashlib.sha1((key + guid).encode()).digest()).decode()

def read_frame(sock):
    header = sock.recv(2)
    if len(header) < 2:
        return None
    opcode = header[0] & 0x0F
    masked = header[1] & 0x80
    length = header[1] & 0x7F
    if length == 126:
        length = struct.unpack("!H", sock.recv(2))[0]
    elif length == 127:
        length = struct.unpack("!Q", sock.recv(8))[0]
    mask = sock.recv(4) if masked else b""
    data = b""
    while len(data) < length:
        chunk = sock.recv(length - len(data))
        if not chunk:
            break
        data += chunk
    if masked:
        data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
    return opcode, data

def send_frame(sock, opcode, data):
    header = bytes([0x80 | opcode])
    length = len(data)
    if length < 126:
        header += bytes([length])
    elif length < 65536:
        header += bytes([126]) + struct.pack("!H", length)
    else:
        header += bytes([127]) + struct.pack("!Q", length)
    sock.sendall(header + data)

class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        log(fmt % args)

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
        log("POST " + self.path)
        log(body)
        log("CSRF " + (self.headers.get("CSRFPreventionToken") or ""))
        if self.path.startswith("/api2/json/access/ticket"):
            self._send({"data": {"ticket": "stand-in-ticket", "CSRFPreventionToken": "stand-in-csrf", "username": "root@pam"}})
            return
        if "/status/" in self.path:
            self._send({"data": "UPID:stand-in"})
            return
        if self.path.endswith("/termproxy"):
            self._send({"data": {"port": 5900, "ticket": "term-ticket", "user": "root@pam"}})
            return
        self.send_error(404)

    def do_GET(self):
        log("GET " + self.path)
        if self.headers.get("Upgrade", "").lower() == "websocket" and "vncwebsocket" in self.path:
            self.connection.sendall(
                (
                    "HTTP/1.1 101 Switching Protocols\r\n"
                    "Upgrade: websocket\r\n"
                    "Connection: Upgrade\r\n"
                    "Sec-WebSocket-Protocol: binary\r\n"
                    "Sec-WebSocket-Accept: " + ws_accept(self.headers.get("Sec-WebSocket-Key", "")) + "\r\n"
                    "\r\n"
                ).encode()
            )
            banner = b"NODESHELL\r\n" if "/nodes/nodeone/vncwebsocket" in self.path and "/lxc/" not in self.path else b"LXCOPEN\r\n"
            authed = False
            while True:
                frame = read_frame(self.connection)
                if frame is None:
                    return
                opcode, data = frame
                if opcode == 8:
                    return
                if opcode != 1 and opcode != 2:
                    continue
                if not authed:
                    log("CONSOLEAUTH " + data.decode("utf-8", "replace").strip())
                    send_frame(self.connection, 2, b"OK" + banner)
                    authed = True
                    continue
                log("CONSOLE " + data.decode("utf-8", "replace"))
            return
        if self.path.startswith("/api2/json/version"):
            self._send({"data": {"version": "8.2.0", "release": "8.2"}})
            return
        if self.path.startswith("/api2/json/cluster/resources"):
            self._send(INVENTORY)
            return
        if "/qemu/104/status/current" in self.path:
            self._send({"data": {"status": "running", "qmpstatus": "paused"}})
            return
        if "/status/current" in self.path:
            self._send({"data": {"status": "running", "qmpstatus": "running"}})
            return
        if "/qemu/101/agent/network-get-interfaces" in self.path:
            self._send({"data": {"result": [{"name": "lo", "ip-addresses": [{"ip-address-type": "ipv4", "ip-address": "127.0.0.1"}]}, {"name": "eth0", "ip-addresses": [{"ip-address-type": "ipv4", "ip-address": "127.0.0.1"}]}]}})
            return
        if "/qemu/105/agent/network-get-interfaces" in self.path:
            self._send({"data": {"result": [{"name": "eth0", "ip-addresses": [{"ip-address-type": "ipv4", "ip-address": "192.0.2.1"}]}]}})
            return
        if "/lxc/102/interfaces" in self.path:
            self._send({"data": [{"name": "eth0", "inet": "127.0.0.1/8"}]})
            return
        self.send_error(404)

httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
with open(port_path, "w", encoding="utf-8") as fh:
    fh.write(str(httpd.server_address[1]))
httpd.serve_forever()
"#;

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

fn open_inventory(pid: u32, home_path: &Path, standin: &ClusterStandIn) {
    add_verified_cluster(pid, home_path, standin);
    click_text(pid, "testconnection");
    let mut text = String::new();
    let shown = wait_until(Duration::from_secs(10), || {
        text = visible_text(pid);
        text.contains("webguest") && text.contains("dnsguest")
    });
    assert!(shown, "inventory is visible, got: {text}");
}

#[test]
fn a_running_qemu_guest_can_be_shut_down() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_inventory(pid, &home_path, &standin);
    click_text(pid, "webguest");
    press(pid, "shutdown");
    let posted = wait_until(Duration::from_secs(6), || {
        standin
            .requests()
            .contains("/api2/json/nodes/nodeone/qemu/101/status/shutdown")
    });
    assert!(
        posted,
        "Shutdown asks the cluster to shut the guest down, got: {}",
        standin.requests()
    );
}

#[test]
fn stopping_a_running_qemu_guest_asks_first() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_inventory(pid, &home_path, &standin);
    click_text(pid, "webguest");
    reveal_text(pid, "stopguest");
    let shown = visible_text(pid).contains("stopguest");
    assert!(
        shown,
        "a running QEMU guest offers Stop guest, got: {}",
        visible_text(pid)
    );
    click_text(pid, "stopguest");
    reveal_text(pid, "stopthisguest");
    let asked = visible_text(pid).contains("stopthisguest");
    assert!(
        asked,
        "Stop guest asks before the cluster is contacted, got: {}",
        visible_text(pid)
    );
    thread::sleep(Duration::from_millis(400));
    assert!(
        !standin
            .requests()
            .contains("/api2/json/nodes/nodeone/qemu/101/status/stop"),
        "Stop guest does not stop the guest before confirmation, got: {}",
        standin.requests()
    );
    reveal_confirm_stop(pid);
    click_confirm_stop(pid);
    let posted = wait_until(Duration::from_secs(6), || {
        standin
            .requests()
            .contains("/api2/json/nodes/nodeone/qemu/101/status/stop")
    });
    assert!(
        posted,
        "Confirm stop asks the cluster to stop the guest, got: {}",
        standin.requests()
    );
}

#[test]
fn resetting_a_running_qemu_guest_asks_first() {
    let standin = ClusterStandIn::start();
    let home = IsolatedHome::new();
    let home_path = home.path().to_path_buf();
    let app = start_app(home);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_inventory(pid, &home_path, &standin);
    click_text(pid, "webguest");
    reveal_text(pid, "resetguest");
    let shown = visible_text(pid).contains("resetguest");
    assert!(
        shown,
        "a running QEMU guest offers Reset guest, got: {}",
        visible_text(pid)
    );
    click_text(pid, "resetguest");
    reveal_text(pid, "resetthisguest");
    let asked = visible_text(pid).contains("resetthisguest");
    assert!(
        asked,
        "Reset guest asks before the cluster is contacted, got: {}",
        visible_text(pid)
    );
    thread::sleep(Duration::from_millis(400));
    assert!(
        !standin
            .requests()
            .contains("/api2/json/nodes/nodeone/qemu/101/status/reset"),
        "Reset guest does not reset the guest before confirmation, got: {}",
        standin.requests()
    );
    reveal_text(pid, "confirmreset");
    click_text(pid, "confirmreset");
    let posted = wait_until(Duration::from_secs(6), || {
        standin
            .requests()
            .contains("/api2/json/nodes/nodeone/qemu/101/status/reset")
    });
    assert!(
        posted,
        "Confirm reset asks the cluster to reset the guest, got: {}",
        standin.requests()
    );
}

struct OpenedInventory {
    standin: ClusterStandIn,
    app: RunningApp,
    pid: u32,
}

fn opened_inventory(home: IsolatedHome, path: Option<&str>) -> OpenedInventory {
    let standin = ClusterStandIn::start();
    let home_path = home.path().to_path_buf();
    let app = start_app_with_path(home, path);
    let pid = app.child.id();
    wait_for_window(pid);
    raise_window(pid);
    open_inventory(pid, &home_path, &standin);
    OpenedInventory { standin, app, pid }
}

fn press(pid: u32, needle: &str) {
    reveal_text(pid, needle);
    assert!(
        visible_text(pid).contains(needle),
        "{needle} is offered, got: {}",
        visible_text(pid)
    );
    click_text(pid, needle);
}

fn wait_for_request(standin: &ClusterStandIn, needle: &str) {
    let seen = wait_until(Duration::from_secs(6), || standin.requests().contains(needle));
    assert!(seen, "the cluster receives {needle}, got: {}", standin.requests());
}

fn wait_for_session_text(pid: u32, needle: &str) {
    let mut text = String::new();
    let seen = wait_until(Duration::from_secs(10), || {
        text = session_text(pid);
        text.contains(needle)
    });
    assert!(seen, "the session view shows {needle}, got: {text}");
}

fn recording_ssh(home: &IsolatedHome) -> (String, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.path().join("bin");
    let log = home.path().join("ssh.log");
    fs::create_dir_all(&dir).expect("ssh stand-in directory");
    let ssh = dir.join("ssh");
    fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\nprintf 'REMOTEOPEN\\n'\nexec /usr/bin/sleep 30\n",
            log.display()
        ),
    )
    .expect("ssh stand-in");
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).expect("ssh stand-in mode");
    (format!("{}:/usr/bin:/bin", dir.display()), log)
}

fn ssh_target(log: &Path) -> String {
    let started = wait_until(Duration::from_secs(8), || log.is_file());
    assert!(started, "system ssh starts");
    thread::sleep(Duration::from_millis(150));
    let line = fs::read_to_string(log).expect("ssh log");
    line.split_whitespace().last().unwrap_or("").to_string()
}

#[test]
fn suspending_asks_first_and_goes_to_disk() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    click_text(opened.pid, "webguest");
    press(opened.pid, "suspendguest");
    reveal_text(opened.pid, "suspendthisguest");
    assert!(
        visible_text(opened.pid).contains("suspendthisguest"),
        "Suspend guest asks first, got: {}",
        visible_text(opened.pid)
    );
    thread::sleep(Duration::from_millis(400));
    assert!(
        !opened.standin.requests().contains("/status/suspend"),
        "Suspend guest waits for confirmation, got: {}",
        opened.standin.requests()
    );
    press(opened.pid, "confirmsuspend");
    wait_for_request(&opened.standin, "/nodes/nodeone/qemu/101/status/suspend");
    wait_for_request(&opened.standin, "todisk=1");
    assert!(opened.standin.requests().contains("CSRF stand-in-csrf"));
}

#[test]
fn pausing_keeps_the_guest_in_memory() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    click_text(opened.pid, "webguest");
    press(opened.pid, "pauseguest");
    wait_for_request(&opened.standin, "/nodes/nodeone/qemu/101/status/suspend");
    assert!(
        !opened.standin.requests().contains("todisk"),
        "Pause guest does not write the guest to disk, got: {}",
        opened.standin.requests()
    );
}

#[test]
fn a_paused_guest_can_be_resumed() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    click_text(opened.pid, "quietguest");
    wait_for_request(&opened.standin, "/qemu/104/status/current");
    press(opened.pid, "resumeguest");
    wait_for_request(&opened.standin, "/nodes/nodeone/qemu/104/status/resume");
}

#[test]
fn an_lxc_guest_offers_its_own_power_actions_and_a_console() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    let pid = opened.pid;
    click_text(pid, "dnsguest");
    reveal_text(pid, "lxcconsole");
    let text = visible_text(pid);
    assert!(
        text.contains("rebootguest") && !text.contains("resetguest") && !text.contains("pauseguest"),
        "an LXC guest offers no QEMU power action, got: {text}"
    );
    click_text(pid, "lxcconsole");
    wait_for_session_text(pid, "lxcopen");
    wait_for_request(&opened.standin, "/nodes/nodeone/lxc/102/termproxy");
    wait_for_request(&opened.standin, "CONSOLEAUTH root@pam:term-ticket");
    wait_for_request(&opened.standin, "CONSOLE 1:");
    focus_window(pid);
    let typed = Command::new("wtype").args(["-d", "20", "uptime"]).status().expect("type");
    assert!(typed.success(), "type into the console");
    wait_for_request(&opened.standin, "CONSOLE 0:1:u");
}

#[test]
fn a_node_shell_opens_in_the_session_view() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    click_text(opened.pid, "nodeone");
    press(opened.pid, "nodeshell");
    wait_for_session_text(opened.pid, "nodeshell");
    wait_for_request(&opened.standin, "/nodes/nodeone/termproxy");
    wait_for_request(&opened.standin, "/nodes/nodeone/vncwebsocket");
}

#[test]
fn ssh_to_a_node_uses_the_node_name_and_leaves_the_ssh_config_alone() {
    let home = IsolatedHome::new();
    let config = home.ssh_dir().join("config");
    fs::write(&config, "Host harbor\n  HostName 192.0.2.9\n").expect("ssh config");
    let before = fs::read(&config).expect("ssh config");
    let (path, log) = recording_ssh(&home);
    let opened = opened_inventory(home, Some(&path));
    click_text(opened.pid, "nodeone");
    press(opened.pid, "sshtonode");
    assert_eq!(ssh_target(&log), "nodeone");
    wait_for_session_text(opened.pid, "remoteopen");
    assert_eq!(fs::read(&config).expect("ssh config"), before);
}

#[test]
fn guest_ssh_uses_the_matching_saved_host_and_leaves_the_ssh_config_alone() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("ssh listener");
    let port = listener.local_addr().expect("ssh port").port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let _ = std::io::Write::write_all(&mut stream, b"SSH-2.0-standin\r\n");
        }
    });
    let home = IsolatedHome::new();
    let config = home.ssh_dir().join("config");
    fs::write(
        &config,
        format!("Host harbor\n  HostName 127.0.0.1\n  Port {port}\n"),
    )
    .expect("ssh config");
    let before = fs::read(&config).expect("ssh config");
    let (path, log) = recording_ssh(&home);
    let opened = opened_inventory(home, Some(&path));
    click_text(opened.pid, "webguest");
    wait_for_request(&opened.standin, "/qemu/101/agent/network-get-interfaces");
    press(opened.pid, "sshtoguest");
    assert_eq!(ssh_target(&log), "harbor");
    assert_eq!(fs::read(&config).expect("ssh config"), before);
    assert!(opened.app.home.path().is_dir());
}

#[test]
fn guest_ssh_stays_hidden_without_an_address_or_an_answer() {
    let opened = opened_inventory(IsolatedHome::new(), None);
    click_text(opened.pid, "faraway");
    wait_for_request(&opened.standin, "/qemu/105/agent/network-get-interfaces");
    // Longer than the SSH probe, so a late answer would be seen.
    thread::sleep(Duration::from_secs(3));
    reveal_text(opened.pid, "addfavorite");
    let text = visible_text(opened.pid);
    assert!(
        text.contains("addfavorite") && !text.contains("sshtoguest"),
        "guest SSH stays hidden when SSH does not answer, got: {text}"
    );
}
