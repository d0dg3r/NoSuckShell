use crate::session::QuickConnectTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum QuickConnectMode {
    Smart,
    Wizard,
    Command,
}

pub fn default_user() -> String {
    let Some(data) = dirs::data_local_dir() else {
        return String::new();
    };
    crate::metadata::load_metadata(&data.join("NoSuckShell Next"))
        .map(|store| store.default_user.trim().to_string())
        .unwrap_or_default()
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
    // ssh would read a leading dash as an option.
    if parsed.host.starts_with('-') || user.starts_with('-') {
        return Err("Host and user cannot start with a dash.".to_string());
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_address_cannot_become_an_ssh_option() {
        let parse = |host: &str, user: &str| {
            parse_request(QuickConnectMode::Smart, host, user, "", "", "", "", false)
        };
        assert!(parse("-oProxyCommand=x", "me").is_err());
        assert!(parse("harbor.example", "-oProxyCommand=x").is_err());
        assert!(parse("harbor.example", "me").is_ok());
    }
}
