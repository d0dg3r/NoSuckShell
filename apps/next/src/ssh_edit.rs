use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const WRITABLE: [&str; 6] = [
    "hostname",
    "user",
    "port",
    "identityfile",
    "proxyjump",
    "proxycommand",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostFields {
    pub alias: String,
    pub host_name: String,
    pub user: String,
    pub port: String,
    pub identity_file: String,
    pub proxy_jump: String,
    pub proxy_command: String,
}

pub fn load_host_fields(ssh_dir: &Path, alias: &str) -> Result<HostFields, String> {
    let location = find_host(ssh_dir, alias)?;
    let content = read_optional(&location.path)?;
    let lines = split_lines(&content);
    let (start, end) = block_range(&lines, alias)
        .ok_or_else(|| "That host is not in the SSH config.".to_string())?;
    Ok(fields_from_block(alias, &lines[start..end]))
}

pub fn save_host_fields(ssh_dir: &Path, alias: &str, fields: &HostFields) -> Result<(), String> {
    let location = find_host(ssh_dir, alias)?;
    let content = read_required(&location.path)?;
    let mut lines = split_lines(&content);
    let ends_with_newline = content.ends_with('\n');
    let (start, end) = block_range(&lines, alias)
        .ok_or_else(|| "That host is not in the SSH config.".to_string())?;
    let rewritten = rewrite_block(&lines[start..end], fields);
    lines.splice(start..end, rewritten);
    write_config(&location.path, &join_lines(&lines, ends_with_newline))
}

pub fn create_host(ssh_dir: &Path, fields: &HostFields) -> Result<(), String> {
    let alias = fields.alias.trim();
    if alias.is_empty() {
        return Err("A host alias is required.".to_string());
    }
    if alias_listed(ssh_dir, alias)? {
        return Err("That host alias is already in the SSH config.".to_string());
    }
    fs::create_dir_all(ssh_dir).map_err(|_| "The SSH config could not be written.".to_string())?;
    let path = ssh_dir.join("config");
    let content = read_optional(&path)?;
    let mut next = content.clone();
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    if !next.is_empty() && !next.ends_with("\n\n") {
        next.push('\n');
    }
    next.push_str(&render_new_block(fields));
    write_config(&path, &next)
}

pub fn delete_host(ssh_dir: &Path, alias: &str) -> Result<(), String> {
    let location = find_host(ssh_dir, alias)?;
    let content = read_required(&location.path)?;
    let mut lines = split_lines(&content);
    let ends_with_newline = content.ends_with('\n') || content.is_empty();
    let (start, end) = block_range(&lines, alias)
        .ok_or_else(|| "That host is not in the SSH config.".to_string())?;
    let aliases = host_aliases(&lines[start]);
    if aliases.len() > 1 {
        lines[start] = host_line_without_alias(&lines[start], alias);
    } else {
        let cut_start = preceding_comment_start(&lines, start);
        lines.drain(cut_start..end);
    }
    write_config(&location.path, &join_lines(&lines, ends_with_newline))
}

pub fn load_raw_config(ssh_dir: &Path) -> Result<String, String> {
    read_optional(&ssh_dir.join("config"))
}

pub fn save_raw_config(ssh_dir: &Path, content: &str) -> Result<(), String> {
    fs::create_dir_all(ssh_dir).map_err(|_| "The SSH config could not be written.".to_string())?;
    write_config(&ssh_dir.join("config"), content)
}

struct HostLocation {
    path: PathBuf,
}

fn find_host(ssh_dir: &Path, alias: &str) -> Result<HostLocation, String> {
    let mut seen = Vec::new();
    find_host_in_file(ssh_dir, &ssh_dir.join("config"), alias, &mut seen)
}

fn find_host_in_file(
    ssh_dir: &Path,
    path: &Path,
    alias: &str,
    seen: &mut Vec<PathBuf>,
) -> Result<HostLocation, String> {
    if seen.iter().any(|seen_path| seen_path == path) {
        return Err("That host is not in the SSH config.".to_string());
    }
    seen.push(path.to_path_buf());
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err("That host is not in the SSH config.".to_string());
        }
        Err(_) => return Err("The SSH config could not be read.".to_string()),
    };
    let lines = split_lines(&content);
    if block_range(&lines, alias).is_some() {
        return Ok(HostLocation {
            path: path.to_path_buf(),
        });
    }
    for line in &lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = directive_value(trimmed, "include") {
            for included in expand_includes(ssh_dir, rest) {
                if let Ok(found) = find_host_in_file(ssh_dir, &included, alias, seen) {
                    return Ok(found);
                }
            }
        }
    }
    Err("That host is not in the SSH config.".to_string())
}

fn alias_listed(ssh_dir: &Path, alias: &str) -> Result<bool, String> {
    match find_host(ssh_dir, alias) {
        Ok(_) => Ok(true),
        Err(error) if error == "That host is not in the SSH config." => Ok(false),
        Err(error) => Err(error),
    }
}

fn fields_from_block(alias: &str, block: &[String]) -> HostFields {
    let mut fields = HostFields {
        alias: alias.to_string(),
        ..HostFields::default()
    };
    for line in block.iter().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if fields.host_name.is_empty()
            && let Some(value) = directive_value(trimmed, "hostname")
        {
            fields.host_name = unquote(value);
            continue;
        }
        if fields.user.is_empty()
            && let Some(value) = directive_value(trimmed, "user")
        {
            fields.user = unquote(value);
            continue;
        }
        if fields.port.is_empty()
            && let Some(value) = directive_value(trimmed, "port")
        {
            fields.port = unquote(value);
            continue;
        }
        if fields.identity_file.is_empty()
            && let Some(value) = directive_value(trimmed, "identityfile")
        {
            fields.identity_file = unquote(value);
            continue;
        }
        if fields.proxy_jump.is_empty()
            && let Some(value) = directive_value(trimmed, "proxyjump")
        {
            fields.proxy_jump = unquote(value);
            continue;
        }
        if fields.proxy_command.is_empty()
            && let Some(value) = directive_value(trimmed, "proxycommand")
        {
            fields.proxy_command = unquote(value);
        }
    }
    fields
}

fn rewrite_block(block: &[String], fields: &HostFields) -> Vec<String> {
    let values = [
        ("HostName", fields.host_name.trim()),
        ("User", fields.user.trim()),
        ("Port", fields.port.trim()),
        ("IdentityFile", fields.identity_file.trim()),
        ("ProxyJump", fields.proxy_jump.trim()),
        ("ProxyCommand", fields.proxy_command.trim()),
    ];
    let mut seen = [false; 6];
    let mut rewritten = Vec::new();
    for (index, line) in block.iter().enumerate() {
        if index == 0 {
            rewritten.push(line.clone());
            continue;
        }
        let trimmed = line.trim();
        if let Some(slot) = writable_slot(trimmed) {
            if seen[slot] {
                continue;
            }
            seen[slot] = true;
            if values[slot].1.is_empty() {
                continue;
            }
            if directive_value(trimmed, WRITABLE[slot])
                .map(unquote)
                .as_deref()
                == Some(values[slot].1)
            {
                rewritten.push(line.clone());
            } else {
                rewritten.push(format!(
                    "{}{} {}",
                    indent_of(line),
                    values[slot].0,
                    values[slot].1
                ));
            }
            continue;
        }
        rewritten.push(line.clone());
    }
    let insert_at = rewritten
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map(|index| index + 1)
        .unwrap_or(rewritten.len());
    let mut missing = Vec::new();
    for (slot, (name, value)) in values.iter().enumerate() {
        if !seen[slot] && !value.is_empty() {
            missing.push(format!("  {name} {value}"));
        }
    }
    rewritten.splice(insert_at..insert_at, missing);
    rewritten
}

fn render_new_block(fields: &HostFields) -> String {
    let mut block = format!("Host {}\n", fields.alias.trim());
    for (name, value) in [
        ("HostName", fields.host_name.trim()),
        ("User", fields.user.trim()),
        ("Port", fields.port.trim()),
        ("IdentityFile", fields.identity_file.trim()),
        ("ProxyJump", fields.proxy_jump.trim()),
        ("ProxyCommand", fields.proxy_command.trim()),
    ] {
        if !value.is_empty() {
            block.push_str(&format!("  {name} {value}\n"));
        }
    }
    block
}

fn writable_slot(line: &str) -> Option<usize> {
    WRITABLE
        .iter()
        .position(|name| directive_value(line, name).is_some())
}

fn block_range(lines: &[String], alias: &str) -> Option<(usize, usize)> {
    let mut start = None;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if directive_value(trimmed, "host").is_some() || directive_value(trimmed, "match").is_some()
        {
            if let Some(start) = start {
                return Some((start, preceding_comment_start(lines, index)));
            }
            if host_aliases(line).iter().any(|item| item == alias) {
                start = Some(index);
            }
        }
    }
    start.map(|start| (start, lines.len()))
}

fn host_aliases(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let Some(rest) = directive_value(trimmed, "host") else {
        return Vec::new();
    };
    rest.split_whitespace()
        .map(|alias| alias.trim_matches('"').to_string())
        .filter(|alias| {
            !alias.is_empty()
                && !alias.contains('*')
                && !alias.contains('?')
                && !alias.starts_with('!')
        })
        .collect()
}

fn host_line_without_alias(line: &str, alias: &str) -> String {
    let indent = indent_of(line);
    let trimmed = line.trim();
    let keyword = if trimmed.to_ascii_lowercase().starts_with("host=") {
        "Host="
    } else {
        "Host "
    };
    let remaining: Vec<String> = host_aliases(line)
        .into_iter()
        .filter(|item| item != alias)
        .collect();
    format!("{indent}{keyword}{}", remaining.join(" "))
}

fn preceding_comment_start(lines: &[String], start: usize) -> usize {
    let mut cut = start;
    while cut > 0 {
        let previous = lines[cut - 1].trim();
        if previous.is_empty() || !previous.starts_with('#') {
            break;
        }
        cut -= 1;
    }
    cut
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
    for raw in rest
        .split_whitespace()
        .map(|part| part.trim_matches('"').to_string())
        .filter(|part| !part.is_empty())
    {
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

fn resolve_include(ssh_dir: &Path, raw: &str) -> PathBuf {
    if let Some(stripped) = raw.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(stripped);
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        ssh_dir.join(path)
    }
}

fn split_lines(content: &str) -> Vec<String> {
    if content.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
    if content.ends_with('\n') {
        lines.pop();
    }
    lines
}

fn join_lines(lines: &[String], ends_with_newline: bool) -> String {
    let mut content = lines.join("\n");
    if ends_with_newline && !content.is_empty() {
        content.push('\n');
    }
    content
}

fn indent_of(line: &str) -> String {
    line.chars().take_while(|ch| ch.is_whitespace()).collect()
}

fn unquote(value: &str) -> String {
    value.trim_matches('"').to_string()
}

fn read_optional(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(content),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err("The SSH config could not be read.".to_string()),
    }
}

fn read_required(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|_| "The SSH config could not be read.".to_string())
}

fn write_config(path: &Path, content: &str) -> Result<(), String> {
    copy_before_write(path)?;
    fs::write(path, content).map_err(|_| "The SSH config could not be written.".to_string())
}

fn copy_before_write(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "The SSH config could not be written.".to_string())?
        .as_secs();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The SSH config could not be written.".to_string())?;
    let backup = path
        .parent()
        .ok_or_else(|| "The SSH config could not be written.".to_string())?
        .join(format!("{file_name}.bak.{timestamp}"));
    fs::copy(path, backup).map_err(|_| "The SSH config could not be written.".to_string())?;
    Ok(())
}
