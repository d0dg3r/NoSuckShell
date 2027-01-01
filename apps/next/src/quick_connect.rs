use std::fs;
use std::path::Path;

use crate::hosts::chosen_ssh_directory;
use crate::session::QuickConnectTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum QuickConnectMode {
    Smart,
    Wizard,
    Command,
}

pub fn default_user() -> String {
    let Ok(ssh_dir) = chosen_ssh_directory() else {
        return String::new();
    };
    read_default_user(&ssh_dir)
}

pub fn parse_request(
    mode: QuickConnectMode,
    host: &str,
    user: &str,
    command: &str,
    identity_file: &str,
    proxy_jump: &str,
    proxy_command: &str,
    auto_trust: bool,
) -> Result<QuickConnectTarget, String> {
    let (parsed_user, host_input) = match mode {
        QuickConnectMode::Command => parse_command(command),
        QuickConnectMode::Smart | QuickConnectMode::Wizard => {
            (user.trim().to_string(), host.trim().to_string())
        }
    };
    let parsed = parse_host_port(&host_input)?;
    if parsed.host.is_empty() {
        return Err("Host is required for quick connect.".to_string());
    }
    let user = if parsed_user.is_empty() {
        default_user()
    } else {
        parsed_user
    };
    Ok(QuickConnectTarget {
        host: parsed.host,
        user,
        port: parsed.port,
        identity_file: identity_file.trim().to_string(),
        proxy_jump: proxy_jump.trim().to_string(),
        proxy_command: proxy_command.trim().to_string(),
        auto_trust,
    })
}

struct ParsedHostPort {
    host: String,
    port: Option<u16>,
}

fn parse_command(value: &str) -> (String, String) {
    let trimmed = value.trim();
    if let Some((user, host)) = trimmed.split_once('@') {
        (user.trim().to_string(), host.trim().to_string())
    } else {
        (String::new(), trimmed.to_string())
    }
}

fn parse_host_port(value: &str) -> Result<ParsedHostPort, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(ParsedHostPort {
            host: String::new(),
            port: None,
        });
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return Ok(ParsedHostPort {
                host: trimmed.to_string(),
                port: None,
            });
        };
        let host = host.trim();
        if host.is_empty() {
            return Ok(ParsedHostPort {
                host: String::new(),
                port: None,
            });
        }
        if after.is_empty() {
            return Ok(ParsedHostPort {
                host: host.to_string(),
                port: None,
            });
        }
        let Some(raw_port) = after.strip_prefix(':') else {
            return Ok(ParsedHostPort {
                host: trimmed.to_string(),
                port: None,
            });
        };
        return Ok(ParsedHostPort {
            host: host.to_string(),
            port: Some(parse_port(raw_port)?),
        });
    }
    let colon_count = trimmed.bytes().filter(|byte| *byte == b':').count();
    if colon_count == 1 {
        let (host, raw_port) = trimmed.split_once(':').expect("one colon");
        let host = host.trim();
        if host.is_empty() {
            return Err("Host is required for quick connect.".to_string());
        }
        return Ok(ParsedHostPort {
            host: host.to_string(),
            port: Some(parse_port(raw_port)?),
        });
    }
    Ok(ParsedHostPort {
        host: trimmed.to_string(),
        port: None,
    })
}

fn parse_port(raw: &str) -> Result<u16, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return Err("Port must be an integer between 1 and 65535.".to_string());
    }
    let port: u32 = trimmed
        .parse()
        .map_err(|_| "Port must be an integer between 1 and 65535.".to_string())?;
    if !(1..=65535).contains(&port) {
        return Err("Port must be an integer between 1 and 65535.".to_string());
    }
    Ok(port as u16)
}

fn read_default_user(ssh_dir: &Path) -> String {
    let path = metadata_path(ssh_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return String::new();
    };
    value
        .get("defaultUser")
        .and_then(|user| user.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn metadata_path(ssh_dir: &Path) -> std::path::PathBuf {
    if let Some(data) = dirs::data_local_dir() {
        let next = data.join("NoSuckShell Next").join("nosuckshell.metadata.json");
        if next.is_file() {
            return next;
        }
    }
    ssh_dir.join("nosuckshell.metadata.json")
}
