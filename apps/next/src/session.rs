use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use freya::terminal::{TerminalBackend, TerminalError, TerminalOutput};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use crate::hosts::{chosen_ssh_directory, platform_ssh_directory};

const CONNECT_TIMEOUT_SECS: u32 = 3;

#[derive(Clone)]
pub struct QuickConnectTarget {
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub identity_file: String,
    pub proxy_jump: String,
    pub proxy_command: String,
    pub auto_trust: bool,
}

enum SessionLaunch {
    Saved { alias: String },
    Quick(QuickConnectTarget),
}

pub struct SessionBackend {
    launch: SessionLaunch,
    writer: Option<Box<dyn Write + Send>>,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    transcript: Arc<Mutex<String>>,
}

impl SessionBackend {
    pub fn transcript(&self) -> Arc<Mutex<String>> {
        self.transcript.clone()
    }
}

impl Drop for SessionBackend {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
        }
    }
}

impl TerminalBackend for SessionBackend {
    fn start(&mut self, output: TerminalOutput) -> Result<(), TerminalError> {
        let ssh = resolve_ssh().map_err(TerminalError::StartError)?;
        let ssh_dir = chosen_ssh_directory().map_err(TerminalError::StartError)?;
        let command = ssh_command(&ssh, &ssh_dir, &self.launch);
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| TerminalError::StartError(error.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| TerminalError::StartError(error.to_string()))?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| TerminalError::StartError(error.to_string()))?;
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| TerminalError::StartError(error.to_string()))?;
        drop(pair.slave);

        let transcript = self.transcript.clone();
        thread::spawn(move || {
            let mut buffer = [0_u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        let chunk = buffer[..count].to_vec();
                        if let Ok(mut text) = transcript.lock() {
                            text.push_str(&String::from_utf8_lossy(&chunk));
                        }
                        if output.write(chunk).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        self.writer = Some(writer);
        self.master = Some(pair.master);
        self.child = Some(child);
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), TerminalError> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| TerminalError::WriteError("The session is not running.".to_string()))?;
        writer
            .write_all(data)
            .and_then(|()| writer.flush())
            .map_err(|error| TerminalError::WriteError(error.to_string()))
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        if let Some(master) = self.master.as_ref() {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }
}

pub fn prepare_session(alias: &str) -> Result<SessionBackend, String> {
    resolve_ssh()?;
    chosen_ssh_directory()?;
    Ok(SessionBackend {
        launch: SessionLaunch::Saved {
            alias: alias.to_string(),
        },
        writer: None,
        master: None,
        child: None,
        transcript: Arc::new(Mutex::new(String::new())),
    })
}

pub fn prepare_quick_session(target: QuickConnectTarget) -> Result<SessionBackend, String> {
    resolve_ssh()?;
    chosen_ssh_directory()?;
    Ok(SessionBackend {
        launch: SessionLaunch::Quick(target),
        writer: None,
        master: None,
        child: None,
        transcript: Arc::new(Mutex::new(String::new())),
    })
}

pub fn resolve_ssh() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Some(found) = windows_ssh() {
            return Ok(found);
        }
    }
    find_on_path("ssh").ok_or_else(|| "The ssh client was not found.".to_string())
}

#[cfg(windows)]
fn windows_ssh() -> Option<PathBuf> {
    let windir = env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let openssh = PathBuf::from(&windir)
        .join("System32")
        .join("OpenSSH")
        .join("ssh.exe");
    if openssh.is_file() {
        return Some(openssh);
    }
    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = env::var_os(key) {
            let git = PathBuf::from(root)
                .join("Git")
                .join("usr")
                .join("bin")
                .join("ssh.exe");
            if git.is_file() {
                return Some(git);
            }
        }
    }
    None
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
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

fn ssh_command(ssh: &Path, ssh_dir: &Path, launch: &SessionLaunch) -> CommandBuilder {
    let mut command = CommandBuilder::new(ssh);
    if platform_ssh_directory().as_deref() != Some(ssh_dir) {
        command.arg("-F");
        command.arg(ssh_dir.join("config"));
    }
    let policy = match launch {
        SessionLaunch::Saved { alias } => host_key_policy(ssh_dir, alias),
        SessionLaunch::Quick(target) if target.auto_trust => "accept-new",
        SessionLaunch::Quick(_) => "ask",
    };
    command.arg("-o");
    command.arg(format!("StrictHostKeyChecking={policy}"));
    command.arg("-o");
    command.arg(format!(
        "UserKnownHostsFile={}",
        ssh_option_path(&ssh_dir.join("known_hosts"))
    ));
    command.arg("-o");
    command.arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"));
    command.arg("-o");
    command.arg("ConnectionAttempts=1");
    match launch {
        SessionLaunch::Saved { alias } => {
            command.arg(alias);
        }
        SessionLaunch::Quick(target) => {
            if let Some(port) = target.port {
                command.arg("-p");
                command.arg(port.to_string());
            }
            if !target.identity_file.is_empty() {
                command.arg("-i");
                command.arg(&target.identity_file);
                command.arg("-o");
                command.arg("IdentitiesOnly=yes");
            }
            if !target.proxy_jump.is_empty() {
                command.arg("-J");
                command.arg(&target.proxy_jump);
            } else if !target.proxy_command.is_empty() {
                command.arg("-o");
                command.arg(format!("ProxyCommand={}", target.proxy_command));
            }
            if target.user.is_empty() {
                command.arg(&target.host);
            } else {
                command.arg(format!("{}@{}", target.user, target.host));
            }
        }
    }
    command.env("TERM", "xterm-256color");
    // Keep password, passphrase, and host-key questions in the session view.
    command.env("SSH_ASKPASS_REQUIRE", "never");
    command
}

fn ssh_option_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.contains(' ') {
        format!("\"{text}\"")
    } else {
        text.into_owned()
    }
}

fn host_key_policy(ssh_dir: &Path, alias: &str) -> &'static str {
    let path = metadata_path(ssh_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return "ask";
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return "ask";
    };
    let Some(host) = value.get("hosts").and_then(|hosts| hosts.get(alias)) else {
        return "ask";
    };
    match host
        .get("strictHostKeyPolicy")
        .and_then(|policy| policy.as_str())
    {
        Some("accept-new") => "accept-new",
        Some("no") => "ask",
        Some("ask") => "ask",
        _ if host
            .get("trustHostDefault")
            .and_then(|flag| flag.as_bool())
            == Some(true) =>
        {
            "accept-new"
        }
        _ => "ask",
    }
}

fn metadata_path(ssh_dir: &Path) -> PathBuf {
    if let Some(data) = dirs::data_local_dir() {
        let next = data.join("NoSuckShell Next").join("nosuckshell.metadata.json");
        if next.is_file() {
            return next;
        }
    }
    ssh_dir.join("nosuckshell.metadata.json")
}

pub fn host_key_question_waiting(transcript: &str) -> bool {
    if host_key_changed(transcript) {
        return false;
    }
    let has_fingerprint = transcript.contains("SHA256:") || transcript.contains("MD5:");
    let asks = transcript.contains('?') || transcript.to_ascii_lowercase().contains("yes/no");
    has_fingerprint && asks
}

pub fn host_key_changed(transcript: &str) -> bool {
    let upper = transcript.to_ascii_uppercase();
    upper.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
        || upper.contains("HOST KEY VERIFICATION FAILED")
}
