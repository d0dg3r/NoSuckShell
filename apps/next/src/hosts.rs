use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::ssh_edit::{self, HostFields};

#[derive(Clone)]
pub struct HostList {
    pub hosts: Vec<ListedHost>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct ListedHost {
    pub alias: String,
    pub host_name: String,
    pub user: String,
    pub port: u16,
}

pub fn chosen_ssh_directory() -> Result<PathBuf, String> {
    let Some(home) = dirs::home_dir() else {
        return Err("The SSH directory choice could not be read.".to_string());
    };
    chosen_ssh_dir(&home)
}

pub fn platform_ssh_directory() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".ssh"))
}

pub fn load_host_list() -> HostList {
    let Some(home) = dirs::home_dir() else {
        return HostList {
            hosts: Vec::new(),
            error: Some("The SSH config could not be read.".to_string()),
        };
    };
    let ssh_dir = match chosen_ssh_dir(&home) {
        Ok(dir) => dir,
        Err(error) => {
            return HostList {
                hosts: Vec::new(),
                error: Some(error),
            };
        }
    };
    let path = ssh_dir.join("config");
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return HostList {
                hosts: Vec::new(),
                error: None,
            };
        }
        Err(_) => {
            return HostList {
                hosts: Vec::new(),
                error: Some("The SSH config could not be read.".to_string()),
            };
        }
    };
    let mut seen_files = HashSet::new();
    let mut hosts = Vec::new();
    match collect_hosts(&ssh_dir, &path, &content, &mut seen_files, &mut hosts) {
        Ok(()) => HostList { hosts, error: None },
        Err(error) => HostList {
            hosts: Vec::new(),
            error: Some(error),
        },
    }
}

pub fn ssh_directory() -> Result<PathBuf, String> {
    let Some(home) = dirs::home_dir() else {
        return Err("The SSH config could not be read.".to_string());
    };
    chosen_ssh_dir(&home)
}

pub fn load_fields(alias: &str) -> Result<HostFields, String> {
    ssh_edit::load_host_fields(&ssh_directory()?, alias)
}

pub fn save_fields(alias: &str, fields: &HostFields) -> Result<(), String> {
    ssh_edit::save_host_fields(&ssh_directory()?, alias, fields)
}

pub fn add_host(fields: &HostFields) -> Result<(), String> {
    ssh_edit::create_host(&ssh_directory()?, fields)
}

pub fn remove_host(alias: &str) -> Result<(), String> {
    ssh_edit::delete_host(&ssh_directory()?, alias)
}

pub fn load_raw() -> Result<String, String> {
    ssh_edit::load_raw_config(&ssh_directory()?)
}

pub fn save_raw(content: &str) -> Result<(), String> {
    ssh_edit::save_raw_config(&ssh_directory()?, content)
}

fn chosen_ssh_dir(home: &Path) -> Result<PathBuf, String> {
    let Some(data_home) = dirs::data_local_dir() else {
        return Ok(home.join(".ssh"));
    };
    let choice = data_home.join("NoSuckShell").join("ssh-path.json");
    let raw = match fs::read_to_string(&choice) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(home.join(".ssh")),
        Err(_) => return Err("The SSH directory choice could not be read.".to_string()),
    };
    let parsed: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|_| "The SSH directory choice could not be read.".to_string())?;
    let Some(override_path) = parsed.get("sshDirOverride") else {
        return Ok(home.join(".ssh"));
    };
    if override_path.is_null() {
        return Ok(home.join(".ssh"));
    }
    let Some(text) = override_path.as_str() else {
        return Err("The SSH directory choice could not be read.".to_string());
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(home.join(".ssh"));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("The SSH directory choice could not be read.".to_string());
    }
    Ok(path)
}

fn collect_hosts(
    ssh_dir: &Path,
    path: &Path,
    content: &str,
    seen_files: &mut HashSet<PathBuf>,
    hosts: &mut Vec<ListedHost>,
) -> Result<(), String> {
    let key = path.to_path_buf();
    if !seen_files.insert(key) {
        return Ok(());
    }
    let mut current_aliases: Vec<String> = Vec::new();
    let mut ports_set: HashSet<String> = HashSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = directive_value(trimmed, "include") {
            for included in expand_includes(ssh_dir, rest) {
                match fs::read_to_string(&included) {
                    Ok(included_content) => {
                        collect_hosts(ssh_dir, &included, &included_content, seen_files, hosts)?;
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(_) => return Err("The SSH config could not be read.".to_string()),
                }
            }
            continue;
        }
        if let Some(rest) = directive_value(trimmed, "host") {
            current_aliases.clear();
            for alias in rest.split_whitespace() {
                let alias = alias.trim_matches('"');
                if alias.is_empty()
                    || alias.contains('*')
                    || alias.contains('?')
                    || alias.starts_with('!')
                {
                    continue;
                }
                if hosts.iter().any(|host| host.alias == alias) {
                    continue;
                }
                current_aliases.push(alias.to_string());
                hosts.push(ListedHost {
                    alias: alias.to_string(),
                    host_name: String::new(),
                    user: String::new(),
                    port: 22,
                });
            }
            continue;
        }
        if directive_value(trimmed, "match").is_some() {
            current_aliases.clear();
            continue;
        }
        if let Some(user) = directive_value(trimmed, "user") {
            let user = user.trim_matches('"');
            for alias in &current_aliases {
                if let Some(host) = hosts.iter_mut().find(|host| host.alias == *alias) {
                    if host.user.is_empty() {
                        host.user = user.to_string();
                    }
                }
            }
        }
        if let Some(host_name) = directive_value(trimmed, "hostname") {
            let host_name = host_name.trim_matches('"');
            for alias in &current_aliases {
                if let Some(host) = hosts.iter_mut().find(|host| host.alias == *alias) {
                    if host.host_name.is_empty() {
                        host.host_name = host_name.to_string();
                    }
                }
            }
        }
        if let Some(port) = directive_value(trimmed, "port") {
            if let Ok(port) = port.parse::<u16>() {
                for alias in &current_aliases {
                    if ports_set.insert(alias.clone()) {
                        if let Some(host) = hosts.iter_mut().find(|host| host.alias == *alias) {
                            host.port = port;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn directive_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let lower = line.to_ascii_lowercase();
    let rest = lower.strip_prefix(name)?;
    if !(rest.is_empty() || rest.starts_with('=') || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    let value = line[name.len()..].trim_start();
    Some(value.strip_prefix('=').unwrap_or(value).trim())
}

fn expand_includes(ssh_dir: &Path, rest: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for raw in split_include_args(rest) {
        let pattern = resolve_include(ssh_dir, &raw);
        let pattern_text = pattern.to_string_lossy();
        if pattern_text.contains('*') || pattern_text.contains('?') || pattern_text.contains('[') {
            if let Ok(matches) = glob::glob(&pattern_text) {
                let mut matched: Vec<PathBuf> = matches.flatten().collect();
                matched.sort();
                paths.extend(matched);
            }
        } else {
            paths.push(pattern);
        }
    }
    paths
}

fn split_include_args(rest: &str) -> Vec<String> {
    rest.split_whitespace()
        .map(|part| part.trim_matches('"').to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn resolve_include(ssh_dir: &Path, raw: &str) -> PathBuf {
    if let Some(stripped) = raw.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(stripped);
        }
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        ssh_dir.join(path)
    }
}
