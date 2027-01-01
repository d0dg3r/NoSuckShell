use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::proxmux_api::{qemu_spice_capable, request_spiceproxy, InventoryItem};
use crate::proxmux_store::StoredCluster;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

pub fn spice_offered(item: &InventoryItem) -> bool {
    item.qemu
        && !item.template
        && item.status == "running"
        && !item.node.trim().is_empty()
        && item.vmid != 0
}

pub fn guest_is_spice_capable(
    cluster: &StoredCluster,
    http_proxy_url: &str,
    item: &InventoryItem,
) -> bool {
    if !spice_offered(item) {
        return false;
    }
    qemu_spice_capable(cluster, http_proxy_url, &item.node, item.vmid).unwrap_or(false)
}

pub fn open_spice_console(
    next_dir: &Path,
    cluster: &StoredCluster,
    http_proxy_url: &str,
    item: &InventoryItem,
) -> Result<(), String> {
    if !guest_is_spice_capable(cluster, http_proxy_url, item) {
        return Err("SPICE is not available for this guest.".to_string());
    }
    let viewer = find_spice_viewer().ok_or_else(|| {
        "No SPICE viewer was found. Install remote-viewer or virt-viewer.".to_string()
    })?;
    let payload = request_spiceproxy(cluster, http_proxy_url, &item.node, item.vmid)
        .map_err(|err| err.message)?;
    let path = write_connection_file(next_dir, item.vmid, &payload)?;
    match Command::new(&viewer)
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // The file holds the SPICE password, so a viewer that gives up must not leave it behind.
            thread::spawn(move || {
                let finished = child.wait().is_ok_and(|status| status.success());
                if !finished {
                    let _ = fs::remove_file(&path);
                }
            });
            Ok(())
        }
        Err(_) => {
            let _ = fs::remove_file(&path);
            Err("The SPICE viewer could not be started.".to_string())
        }
    }
}

pub fn remove_leftover_spice_files(next_dir: &Path) {
    let Ok(entries) = fs::read_dir(next_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with("spice-") && name.ends_with(".vv") {
            let _ = fs::remove_file(path);
        }
    }
}

fn write_connection_file(next_dir: &Path, vmid: u64, payload: &Value) -> Result<PathBuf, String> {
    let object = payload.as_object().ok_or_else(|| {
        "The SPICE connection could not be requested.".to_string()
    })?;
    let kind = object
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if kind != "spice" {
        return Err("The SPICE connection is missing type=spice.".to_string());
    }
    fs::create_dir_all(next_dir).map_err(|_| {
        "The NoSuckShell Next data directory could not be created.".to_string()
    })?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let path = next_dir.join(format!("spice-{vmid}-{stamp}.vv"));
    let mut body = String::from("[virt-viewer]\n");
    for (key, value) in object {
        if key == "delete-this-file" {
            continue;
        }
        let Some(text) = scalar_text(value) else {
            continue;
        };
        body.push_str(key);
        body.push('=');
        body.push_str(&text);
        body.push('\n');
    }
    body.push_str("delete-this-file=1\n");
    if write_private_file(&path, &body).is_err() {
        let _ = fs::remove_file(&path);
        return Err("The SPICE connection file could not be written.".to_string());
    }
    Ok(path)
}

// Create the file with its final mode, so the password is never readable by others.
fn write_private_file(path: &Path, body: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)?.write_all(body.as_bytes())
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        // A raw line break would end the value, so keep it in the escaped form.
        Value::String(text) => Some(text.replace('\r', "").replace('\n', "\\n")),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

fn find_spice_viewer() -> Option<PathBuf> {
    find_named_viewer("remote-viewer").or_else(|| find_named_viewer("virt-viewer"))
}

fn find_named_viewer(name: &str) -> Option<PathBuf> {
    for dir in viewer_search_dirs() {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn viewer_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    #[cfg(windows)]
    {
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(root) = std::env::var_os(key) {
                dirs.push(PathBuf::from(&root).join("VirtViewer").join("bin"));
                dirs.push(PathBuf::from(root).join("virt-viewer").join("bin"));
            }
        }
    }
    dirs
}
