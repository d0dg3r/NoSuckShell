use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const JUMP_HOST_TAG: &str = "jumphost";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostKeyPolicy {
    #[default]
    Ask,
    AcceptNew,
}

impl<'de> Deserialize<'de> for HostKeyPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "accept-new" => Self::AcceptNew,
            _ => Self::Ask,
        })
    }
}

impl HostKeyPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::AcceptNew => "Accept new",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMetadata {
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(rename = "lastUsedAt", default)]
    pub last_used_at: Option<u64>,
    #[serde(rename = "isJumpHost", default)]
    pub is_jump_host: bool,
    #[serde(rename = "strictHostKeyPolicy", default)]
    pub host_key_policy: HostKeyPolicy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMetadataStore {
    #[serde(rename = "defaultUser", default)]
    pub default_user: String,
    #[serde(default)]
    pub hosts: HashMap<String, HostMetadata>,
}

impl HostMetadataStore {
    pub fn host(&self, alias: &str) -> HostMetadata {
        self.hosts.get(alias).cloned().unwrap_or_default()
    }

    pub fn host_mut(&mut self, alias: &str) -> &mut HostMetadata {
        self.hosts.entry(alias.to_string()).or_default()
    }
}

pub fn metadata_path(data_dir: &Path) -> PathBuf {
    data_dir.join("host-metadata.json")
}

pub fn load_metadata(data_dir: &Path) -> Result<HostMetadataStore, String> {
    let path = metadata_path(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(HostMetadataStore::default()),
        Err(_) => return Err("The host metadata could not be read.".to_string()),
    };
    serde_json::from_str(&raw).map_err(|_| "The host metadata could not be read.".to_string())
}

pub fn save_metadata(data_dir: &Path, store: &HostMetadataStore) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|_| "The host metadata could not be saved.".to_string())?;
    let path = metadata_path(data_dir);
    let raw = serde_json::to_string_pretty(store)
        .map_err(|_| "The host metadata could not be saved.".to_string())?;
    fs::write(&path, raw).map_err(|_| "The host metadata could not be saved.".to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn normalize_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_string();
        if tag.is_empty() {
            continue;
        }
        if unique
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&tag))
        {
            continue;
        }
        unique.push(tag);
    }
    unique.sort_by(|left, right| left.to_lowercase().cmp(&right.to_lowercase()).then(left.cmp(right)));
    unique
}

pub fn parse_tag_draft(draft: &str) -> Vec<String> {
    normalize_tags(draft.split(',').map(str::to_string))
}

pub fn sync_jump_host_tag(tags: &[String], is_jump_host: bool) -> Vec<String> {
    let mut next: Vec<String> = tags
        .iter()
        .filter(|tag| !tag.eq_ignore_ascii_case(JUMP_HOST_TAG))
        .cloned()
        .collect();
    if is_jump_host {
        next.push(JUMP_HOST_TAG.to_string());
    }
    normalize_tags(next)
}

pub fn last_use_label(last_used_at: Option<u64>) -> String {
    match last_used_at {
        Some(seconds) => seconds.to_string(),
        None => "Never".to_string(),
    }
}
