use std::env;
#[cfg(unix)]
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use freya::terminal::{TerminalBackend, TerminalError, TerminalOutput};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use crate::hosts::{chosen_ssh_directory, platform_ssh_directory};
use crate::identity::{resolve_session, SessionOverrides};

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

enum SessionKind {
    Quick(QuickConnectTarget),
    Ssh {
        alias: String,
        overrides: SessionOverrides,
    },
    Local {
        shell: PathBuf,
    },
}

pub struct SessionBackend {
    kind: SessionKind,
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
        let command = match &self.kind {
            SessionKind::Ssh { alias, overrides } => {
                let ssh = resolve_ssh().map_err(TerminalError::StartError)?;
                let ssh_dir = chosen_ssh_directory().map_err(TerminalError::StartError)?;
                ssh_command(&ssh, &ssh_dir, alias, overrides)
            }
            SessionKind::Quick(target) => {
                let ssh = resolve_ssh().map_err(TerminalError::StartError)?;
                let ssh_dir = chosen_ssh_directory().map_err(TerminalError::StartError)?;
                quick_command(&ssh, &ssh_dir, target)
            }
            SessionKind::Local { shell } => local_shell_command(shell),
        };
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
    let overrides = resolve_session(alias)?;
    Ok(SessionBackend {
        kind: SessionKind::Ssh {
            alias: alias.to_string(),
            overrides,
        },
        writer: None,
        master: None,
        child: None,
        transcript: Arc::new(Mutex::new(String::new())),
    })
}

/// A session to a typed address. No host binding applies.
pub fn prepare_quick_session(target: QuickConnectTarget) -> Result<SessionBackend, String> {
    resolve_ssh()?;
    chosen_ssh_directory()?;
    Ok(SessionBackend {
        kind: SessionKind::Quick(target),
        writer: None,
        master: None,
        child: None,
        transcript: Arc::new(Mutex::new(String::new())),
    })
}

pub fn prepare_local_session() -> Result<SessionBackend, String> {
    let shell = resolve_local_shell()?;
    Ok(SessionBackend {
        kind: SessionKind::Local { shell },
        writer: None,
        master: None,
        child: None,
        transcript: Arc::new(Mutex::new(String::new())),
    })
}

fn resolve_local_shell() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        return usual_windows_shell();
    }
    #[cfg(not(windows))]
    {
        if let Ok(shell) = env::var("SHELL") {
            let trimmed = shell.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed));
            }
        }
        if let Some(shell) = account_login_shell() {
            return Ok(shell);
        }
        Ok(PathBuf::from("/bin/sh"))
    }
}

#[cfg(windows)]
fn usual_windows_shell() -> Result<PathBuf, String> {
    if let Ok(windir) = env::var("WINDIR") {
        let powershell = PathBuf::from(&windir)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if powershell.is_file() {
            return Ok(powershell);
        }
        let cmd = PathBuf::from(&windir).join("System32").join("cmd.exe");
        if cmd.is_file() {
            return Ok(cmd);
        }
    }
    find_on_path("powershell")
        .or_else(|| find_on_path("cmd"))
        .ok_or_else(|| "The local shell was not found.".to_string())
}

#[cfg(not(windows))]
fn account_login_shell() -> Option<PathBuf> {
    let user = env::var("USER").or_else(|_| env::var("LOGNAME")).ok()?;
    let passwd = fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let mut fields = line.split(':');
        let Some(name) = fields.next() else {
            continue;
        };
        if name != user {
            continue;
        }
        let Some(shell) = fields.nth(5).map(str::trim) else {
            continue;
        };
        if !shell.is_empty() {
            return Some(PathBuf::from(shell));
        }
    }
    None
}

fn local_shell_command(shell: &Path) -> CommandBuilder {
    let mut command = CommandBuilder::new(shell);
    #[cfg(not(windows))]
    command.arg("-l");
    command.env("TERM", "xterm-256color");
    command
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

fn ssh_base_command(ssh: &Path, ssh_dir: &Path, policy: &str) -> CommandBuilder {
    let mut command = CommandBuilder::new(ssh);
    if platform_ssh_directory().as_deref() != Some(ssh_dir) {
        command.arg("-F");
        command.arg(ssh_dir.join("config"));
    }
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
    command.env("TERM", "xterm-256color");
    // Keep password, passphrase, and host-key questions in the session view.
    command.env("SSH_ASKPASS_REQUIRE", "never");
    command
}

fn quick_command(ssh: &Path, ssh_dir: &Path, target: &QuickConnectTarget) -> CommandBuilder {
    let policy = if target.auto_trust { "accept-new" } else { "ask" };
    let mut command = ssh_base_command(ssh, ssh_dir, policy);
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
    command
}

fn ssh_command(
    ssh: &Path,
    ssh_dir: &Path,
    alias: &str,
    overrides: &SessionOverrides,
) -> CommandBuilder {
    let mut command = ssh_base_command(ssh, ssh_dir, host_key_policy(ssh_dir, alias));
    if let Some(user) = overrides.user.as_deref() {
        command.arg("-o");
        command.arg(format!("User={user}"));
    }
    if let Some(host_name) = overrides.host_name.as_deref() {
        command.arg("-o");
        command.arg(format!("HostName={host_name}"));
    }
    if let Some(identity) = overrides.identity_file.as_deref() {
        command.arg("-i");
        command.arg(identity);
        if overrides.identities_only {
            command.arg("-o");
            command.arg("IdentitiesOnly=yes");
        }
    }
    if let Some(jump) = overrides.proxy_jump.as_deref() {
        command.arg("-o");
        command.arg(format!("ProxyJump={jump}"));
    } else if let Some(proxy) = overrides.proxy_command.as_deref() {
        command.arg("-o");
        command.arg(format!("ProxyCommand={proxy}"));
    }
    command.arg(alias);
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

fn host_key_policy(_ssh_dir: &Path, alias: &str) -> &'static str {
    let Some(data) = dirs::data_local_dir() else {
        return "ask";
    };
    let Ok(store) = crate::metadata::load_metadata(&data.join("NoSuckShell Next")) else {
        return "ask";
    };
    match store.host(alias).host_key_policy {
        crate::metadata::HostKeyPolicy::AcceptNew => "accept-new",
        crate::metadata::HostKeyPolicy::Ask => "ask",
    }
}

/// True while the host-key question is the last thing in the transcript. Once it is answered,
/// "yes" from Trust host would reach the remote shell.
pub fn host_key_question_waiting(transcript: &str) -> bool {
    if host_key_changed(transcript) {
        return false;
    }
    if !(transcript.contains("SHA256:") || transcript.contains("MD5:")) {
        return false;
    }
    if let Some((_, answer)) = transcript.rsplit_once(['?', '？']) {
        return answer.trim().is_empty();
    }
    transcript
        .to_ascii_lowercase()
        .rsplit_once("yes/no")
        .is_some_and(|(_, answer)| !answer.contains('\n'))
}

/// Drop NUL and other control characters except newline, CR, and tab.
/// A replacement character means the clipboard was not text, so nothing is pasted.
pub fn sanitize_paste(input: &str) -> String {
    if input.contains('\u{FFFD}') {
        return String::new();
    }
    let mut out = String::new();
    for ch in input.chars() {
        if ch == '\0' {
            continue;
        }
        if ch == '\n' || ch == '\r' || ch == '\t' {
            out.push(ch);
            continue;
        }
        let code = ch as u32;
        if code < 0x20 || code == 0x7f || (0x80..=0x9f).contains(&code) {
            continue;
        }
        out.push(ch);
    }
    out
}

pub fn host_key_changed(transcript: &str) -> bool {
    let upper = transcript.to_ascii_uppercase();
    upper.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
        || upper.contains("HOST KEY VERIFICATION FAILED")
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUESTION: &str = "ED25519 key fingerprint is SHA256:abc.\r\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";

    #[test]
    fn a_host_key_question_waits_until_it_is_answered() {
        assert!(host_key_question_waiting(QUESTION));
        assert!(!host_key_question_waiting(&format!("{QUESTION}yes\r\n")));
        assert!(!host_key_question_waiting(&format!(
            "{QUESTION}yes\r\nWelcome. 256 SHA256:def\r\n$ "
        )));
        assert!(host_key_question_waiting(
            "SHA256:abc\r\nWeiter verbinden (yes/no/[fingerprint]) "
        ));
        assert!(!host_key_question_waiting("Password? "));
    }
}
