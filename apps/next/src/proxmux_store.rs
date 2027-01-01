use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::proxmux_secret::{decrypt_secret, encrypt_secret, master_key, EncryptedSecret};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProxmuxFile {
    #[serde(default)]
    pub active_cluster_id: Option<String>,
    #[serde(default)]
    pub clusters: Vec<StoredCluster>,
    #[serde(default)]
    pub http_proxy_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCluster {
    pub id: String,
    pub name: String,
    pub url: String,
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_encrypted: Option<EncryptedSecret>,
    #[serde(default)]
    pub totp: String,
    #[serde(default)]
    pub failover_urls: Vec<String>,
    #[serde(default)]
    pub allow_insecure_tls: bool,
    #[serde(default)]
    pub trusted_cert_pem: String,
    #[serde(default)]
    pub favorites: Vec<String>,
}

pub fn store_path(next_dir: &Path) -> PathBuf {
    next_dir.join("proxmux.json")
}

pub fn load(next_dir: &Path) -> ProxmuxFile {
    let path = store_path(next_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return ProxmuxFile::default();
    };
    let mut file: ProxmuxFile = serde_json::from_str(&raw).unwrap_or_default();
    let key = master_key(next_dir);
    for cluster in &mut file.clusters {
        if let Some(secret) = cluster.password_encrypted.clone() {
            cluster.password = match key.as_deref() {
                Some(passphrase) => decrypt_secret(passphrase, &secret).unwrap_or_default(),
                None => String::new(),
            };
        }
    }
    file
}

pub fn save(next_dir: &Path, state: &ProxmuxFile) -> Result<(), String> {
    fs::create_dir_all(next_dir).map_err(|_| {
        "The NoSuckShell Next data directory could not be created.".to_string()
    })?;
    let path = store_path(next_dir);
    let mut stored = state.clone();
    let key = master_key(next_dir);
    for cluster in &mut stored.clusters {
        if cluster.password.trim().is_empty() {
            continue;
        }
        if let Some(passphrase) = key.as_deref() {
            let secret = encrypt_secret(passphrase, &cluster.password)?;
            cluster.password.clear();
            cluster.password_encrypted = Some(secret);
        } else {
            cluster.password_encrypted = None;
        }
    }
    let raw = serde_json::to_string_pretty(&stored)
        .map_err(|_| "PROXMUX clusters could not be saved.".to_string())?;
    fs::write(&path, raw).map_err(|_| "PROXMUX clusters could not be saved.".to_string())?;
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&path)
            .map_err(|_| "PROXMUX clusters could not be saved.".to_string())?
            .permissions();
        perms.set_mode(0o600);
        fs::set_permissions(&path, perms)
            .map_err(|_| "PROXMUX clusters could not be saved.".to_string())?;
    }
    Ok(())
}

pub fn new_cluster_id(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        format!("cluster-{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0))
    } else {
        format!("{slug}-{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0))
    }
}
