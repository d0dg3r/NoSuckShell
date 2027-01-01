use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hosts::ListedHost;
use crate::metadata::{HostMetadata, HostMetadataStore};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewProfile {
    pub id: String,
    pub name: String,
    pub order: i64,
    #[serde(rename = "filterGroup", default)]
    pub filter_group: FilterGroup,
    #[serde(rename = "sortRules", default)]
    pub sort_rules: Vec<SortRule>,
    #[serde(rename = "createdAt", default)]
    pub created_at: u64,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterGroup {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub rules: Vec<FilterRule>,
    #[serde(default)]
    pub groups: Vec<FilterGroup>,
}

impl Default for FilterGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            mode: default_mode(),
            rules: Vec::new(),
            groups: Vec::new(),
        }
    }
}

fn default_mode() -> String {
    "and".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterRule {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_field")]
    pub field: String,
    #[serde(default = "default_operator")]
    pub operator: String,
    #[serde(default)]
    pub value: String,
}

fn default_field() -> String {
    "host".to_string()
}

fn default_operator() -> String {
    "contains".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SortRule {
    #[serde(default = "default_field")]
    pub field: String,
    #[serde(default = "default_direction")]
    pub direction: String,
}

fn default_direction() -> String {
    "asc".to_string()
}

pub fn views_path(data_dir: &Path) -> PathBuf {
    data_dir.join("host-list-views.json")
}

pub fn load_views(data_dir: &Path) -> Result<Vec<ViewProfile>, String> {
    let path = views_path(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("The host-list views could not be read.".to_string()),
    };
    let mut views: Vec<ViewProfile> =
        serde_json::from_str(&raw).map_err(|_| "The host-list views could not be read.".to_string())?;
    views.sort_by_key(|view| view.order);
    Ok(views)
}

pub fn save_views(data_dir: &Path, views: &[ViewProfile]) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|_| "The host-list views could not be saved.".to_string())?;
    let path = views_path(data_dir);
    let raw = serde_json::to_string_pretty(views)
        .map_err(|_| "The host-list views could not be saved.".to_string())?;
    fs::write(&path, raw).map_err(|_| "The host-list views could not be saved.".to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub struct HostRow<'a> {
    pub host: &'a ListedHost,
    pub metadata: HostMetadata,
    pub display_user: String,
    pub connected: bool,
}

pub fn display_user(host: &ListedHost, store: &HostMetadataStore) -> String {
    if !host.user.trim().is_empty() {
        host.user.clone()
    } else if !store.default_user.trim().is_empty() {
        store.default_user.clone()
    } else {
        String::new()
    }
}

pub fn host_matches_search(row: &HostRow<'_>, search: &str) -> bool {
    let needle = search.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let host_name = if row.host.host_name.trim().is_empty() {
        row.host.alias.as_str()
    } else {
        row.host.host_name.as_str()
    };
    let haystack = format!("{} {} {}", row.host.alias, host_name, row.display_user).to_lowercase();
    haystack.contains(&needle)
}

pub fn evaluate_group(row: &HostRow<'_>, group: &FilterGroup) -> bool {
    let mut parts: Vec<bool> = group
        .rules
        .iter()
        .map(|rule| evaluate_rule(row, rule))
        .collect();
    parts.extend(group.groups.iter().map(|child| evaluate_group(row, child)));
    if parts.is_empty() {
        return true;
    }
    if group.mode.eq_ignore_ascii_case("or") {
        parts.into_iter().any(|part| part)
    } else {
        parts.into_iter().all(|part| part)
    }
}

fn evaluate_rule(row: &HostRow<'_>, rule: &FilterRule) -> bool {
    match rule.field.as_str() {
        "host" => compare_text(&row.host.alias, &rule.value, &rule.operator),
        "hostName" => compare_text(&row.host.host_name, &rule.value, &rule.operator),
        "user" => compare_text(&row.display_user, &rule.value, &rule.operator),
        "port" => compare_port(row.host.port, &rule.value, &rule.operator),
        "status" => compare_text(
            if row.connected {
                "connected"
            } else {
                "disconnected"
            },
            &rule.value,
            &rule.operator,
        ),
        "favorite" => compare_bool(row.metadata.favorite, &rule.value, &rule.operator),
        "recent" => compare_bool(row.metadata.last_used_at.is_some(), &rule.value, &rule.operator),
        "tag" => compare_tag(&row.metadata.tags, &rule.value, &rule.operator),
        _ => true,
    }
}

fn compare_text(haystack: &str, needle: &str, operator: &str) -> bool {
    let haystack = haystack.to_lowercase();
    let needle = needle.trim().to_lowercase();
    match operator {
        "equals" => haystack == needle,
        "not_equals" => haystack != needle,
        "contains" => needle.is_empty() || haystack.contains(&needle),
        "starts_with" => needle.is_empty() || haystack.starts_with(&needle),
        "ends_with" => needle.is_empty() || haystack.ends_with(&needle),
        "greater_than" => haystack > needle,
        "less_than" => haystack < needle,
        "in" => {
            let tokens: Vec<String> = needle
                .split(',')
                .map(|token| token.trim().to_string())
                .filter(|token| !token.is_empty())
                .collect();
            tokens.is_empty() || tokens.iter().any(|token| token == &haystack)
        }
        _ => true,
    }
}

fn compare_port(port: u16, raw: &str, operator: &str) -> bool {
    let parsed = raw.trim().parse::<u16>().ok();
    match operator {
        "equals" => parsed == Some(port),
        "not_equals" => parsed.is_some() && parsed != Some(port),
        "contains" => raw.trim().is_empty() || port.to_string().contains(raw.trim()),
        "starts_with" => raw.trim().is_empty() || port.to_string().starts_with(raw.trim()),
        "ends_with" => raw.trim().is_empty() || port.to_string().ends_with(raw.trim()),
        "greater_than" => parsed.is_some_and(|value| port > value),
        "less_than" => parsed.is_some_and(|value| port < value),
        "in" => {
            let tokens: Vec<u16> = raw
                .split(',')
                .filter_map(|token| token.trim().parse().ok())
                .collect();
            tokens.is_empty() || tokens.contains(&port)
        }
        _ => true,
    }
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_lowercase().as_str() {
        "true" | "yes" | "1" | "y" | "on" => Some(true),
        "false" | "no" | "0" | "n" | "off" => Some(false),
        _ => None,
    }
}

fn compare_bool(actual: bool, raw: &str, operator: &str) -> bool {
    let Some(expected) = parse_bool(raw) else {
        return false;
    };
    match operator {
        "equals" => actual == expected,
        "not_equals" => actual != expected,
        _ => compare_text(
            if actual { "true" } else { "false" },
            if expected { "true" } else { "false" },
            operator,
        ),
    }
}

fn compare_tag(tags: &[String], raw: &str, operator: &str) -> bool {
    let tags: Vec<String> = tags
        .iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect();
    let value = raw.trim().to_lowercase();
    match operator {
        "equals" => value.is_empty() || tags.iter().any(|tag| tag == &value),
        "not_equals" => value.is_empty() || !tags.iter().any(|tag| tag == &value),
        "contains" => value.is_empty() || tags.iter().any(|tag| tag.contains(&value)),
        "starts_with" => value.is_empty() || tags.iter().any(|tag| tag.starts_with(&value)),
        "ends_with" => value.is_empty() || tags.iter().any(|tag| tag.ends_with(&value)),
        "in" => {
            let tokens: Vec<String> = value
                .split(',')
                .map(|token| token.trim().to_string())
                .filter(|token| !token.is_empty())
                .collect();
            tokens.is_empty() || tags.iter().any(|tag| tokens.iter().any(|token| token == tag))
        }
        _ => true,
    }
}

pub fn compare_rows(left: &HostRow<'_>, right: &HostRow<'_>, rules: &[SortRule]) -> std::cmp::Ordering {
    for rule in rules {
        let ordering = match rule.field.as_str() {
            "host" => left.host.alias.to_lowercase().cmp(&right.host.alias.to_lowercase()),
            "hostName" => left
                .host
                .host_name
                .to_lowercase()
                .cmp(&right.host.host_name.to_lowercase()),
            "user" => left.display_user.to_lowercase().cmp(&right.display_user.to_lowercase()),
            "port" => left.host.port.cmp(&right.host.port),
            "lastUsedAt" => left
                .metadata
                .last_used_at
                .unwrap_or(0)
                .cmp(&right.metadata.last_used_at.unwrap_or(0)),
            "status" => left.connected.cmp(&right.connected),
            "favorite" => left.metadata.favorite.cmp(&right.metadata.favorite),
            _ => std::cmp::Ordering::Equal,
        };
        let ordering = if rule.direction.eq_ignore_ascii_case("desc") {
            ordering.reverse()
        } else {
            ordering
        };
        if ordering != std::cmp::Ordering::Equal {
            return ordering;
        }
    }
    left.host
        .alias
        .to_lowercase()
        .cmp(&right.host.alias.to_lowercase())
}

pub fn default_all_order(left: &HostRow<'_>, right: &HostRow<'_>) -> std::cmp::Ordering {
    right
        .connected
        .cmp(&left.connected)
        .then(right.metadata.favorite.cmp(&left.metadata.favorite))
        .then(
            left.host
                .alias
                .to_lowercase()
                .cmp(&right.host.alias.to_lowercase()),
        )
}
