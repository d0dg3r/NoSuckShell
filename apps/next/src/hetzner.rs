use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use argon2::Argon2;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HetznerState {
    #[serde(default)]
    pub active_project_id: Option<String>,
    #[serde(default)]
    pub projects: Vec<StoredProject>,
    #[serde(default)]
    pub favorites: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredProject {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_token_encrypted: Option<EncryptedToken>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedToken {
    pub ciphertext: String,
    pub salt: String,
    pub nonce: String,
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("hetzner.json")
}

pub fn load_state(data_dir: &Path) -> HetznerState {
    let path = state_path(data_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return HetznerState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn read_master_key_file(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn master_key(data_dir: &Path) -> Option<String> {
    if let Ok(value) = std::env::var("NOSUCKSHELL_MASTER_KEY") {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(secret) = read_master_key_file(&data_dir.join("nosuckshell.master.key")) {
        return Some(secret);
    }
    // Until takeover copies the secret, the old key stays in the chosen SSH directory.
    let ssh_dir = crate::hosts::ssh_directory().ok()?;
    read_master_key_file(&ssh_dir.join("nosuckshell.master.key"))
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|err| err.to_string())?;
    Ok(bytes)
}

fn encrypt_token(secret: &str, plaintext: &str) -> Result<EncryptedToken, String> {
    let salt = random_bytes::<16>()?;
    let nonce = random_bytes::<12>()?;
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(secret.as_bytes(), &salt, &mut key)
        .map_err(|err| err.to_string())?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|err| err.to_string())?;
    Ok(EncryptedToken {
        ciphertext: B64.encode(ciphertext),
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
    })
}

fn decrypt_token(secret: &str, encrypted: &EncryptedToken) -> Result<String, String> {
    let ciphertext = B64
        .decode(&encrypted.ciphertext)
        .map_err(|err| err.to_string())?;
    let salt = B64.decode(&encrypted.salt).map_err(|err| err.to_string())?;
    let nonce = B64
        .decode(&encrypted.nonce)
        .map_err(|err| err.to_string())?;
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(secret.as_bytes(), &salt, &mut key)
        .map_err(|err| err.to_string())?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let decrypted = cipher
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
        .map_err(|_| "Enter the API token again.".to_string())?;
    String::from_utf8(decrypted).map_err(|err| err.to_string())
}

fn protect_tokens(data_dir: &Path, state: &mut HetznerState) -> Result<(), String> {
    let Some(secret) = master_key(data_dir) else {
        return Ok(());
    };
    for project in &mut state.projects {
        if let Some(token) = project.api_token.take() {
            if !token.trim().is_empty() {
                project.api_token_encrypted = Some(encrypt_token(&secret, token.trim())?);
            }
        }
    }
    Ok(())
}

pub fn save_state(data_dir: &Path, state: &HetznerState) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|err| err.to_string())?;
    let mut protected = state.clone();
    protect_tokens(data_dir, &mut protected)?;
    let raw = serde_json::to_string_pretty(&protected).map_err(|err| err.to_string())?;
    let path = state_path(data_dir);
    fs::write(&path, raw).map_err(|err| err.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path)
            .map_err(|err| err.to_string())?
            .permissions();
        perms.set_mode(0o600);
        fs::set_permissions(&path, perms).map_err(|err| err.to_string())?;
    }
    Ok(())
}

pub fn edit_project(
    data_dir: &Path,
    id: &str,
    name: &str,
    token: &str,
) -> Result<HetznerState, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Project name is required.".to_string());
    }
    let mut state = load_state(data_dir);
    let Some(project) = state.projects.iter_mut().find(|project| project.id == id) else {
        return Err("Hetzner project was not found.".to_string());
    };
    project.name = name.to_string();
    let token = token.trim();
    if !token.is_empty() {
        project.api_token = Some(token.to_string());
        project.api_token_encrypted = None;
    }
    save_state(data_dir, &state)?;
    Ok(state)
}

pub fn set_active_project(data_dir: &Path, id: &str) -> Result<HetznerState, String> {
    let mut state = load_state(data_dir);
    if !state.projects.iter().any(|project| project.id == id) {
        return Err("Hetzner project was not found.".to_string());
    }
    state.active_project_id = Some(id.to_string());
    save_state(data_dir, &state)?;
    Ok(state)
}

pub fn remove_project(data_dir: &Path, id: &str) -> Result<HetznerState, String> {
    let mut state = load_state(data_dir);
    let before = state.projects.len();
    state.projects.retain(|project| project.id != id);
    if state.projects.len() == before {
        return Err("Hetzner project was not found.".to_string());
    }
    if state.active_project_id.as_deref() == Some(id) {
        state.active_project_id = state.projects.first().map(|project| project.id.clone());
    }
    save_state(data_dir, &state)?;
    Ok(state)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HetznerServer {
    pub id: String,
    pub name: String,
    pub status: String,
    pub ipv4: String,
    pub ipv6: String,
    pub server_type: String,
    pub cpu: String,
    pub memory: String,
    pub disk: String,
    pub datacenter: String,
    pub image: String,
}

pub fn api_base() -> String {
    std::env::var("NOSUCKSHELL_HETZNER_API")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://api.hetzner.cloud".to_string())
}

fn http_timeout(data_dir: &Path) -> Duration {
    let path = data_dir.join("preferences.json");
    let secs = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.get("httpRequestTimeoutSecs").and_then(|v| v.as_u64()))
        .unwrap_or(30)
        .clamp(5, 600);
    Duration::from_secs(secs)
}

fn http_client(data_dir: &Path) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(http_timeout(data_dir))
        .no_proxy()
        .build()
        .map_err(|err| err.to_string())
}

fn project_token(data_dir: &Path, project: &StoredProject) -> Result<String, String> {
    if let Some(token) = project
        .api_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        return Ok(token.to_string());
    }
    let Some(encrypted) = &project.api_token_encrypted else {
        return Err("Enter the API token again.".to_string());
    };
    let Some(secret) = master_key(data_dir) else {
        return Err("Enter the API token again.".to_string());
    };
    decrypt_token(&secret, encrypted)
}

fn map_server(value: &Value) -> HetznerServer {
    let server_type = value.get("server_type");
    let cores = server_type
        .and_then(|v| v.get("cores"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let memory = server_type
        .and_then(|v| v.get("memory"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let disk = server_type
        .and_then(|v| v.get("disk"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    HetznerServer {
        id: value
            .get("id")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            .to_string(),
        name: value
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        status: value
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        ipv4: value
            .pointer("/public_net/ipv4/ip")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        ipv6: value
            .pointer("/public_net/ipv6/ip")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        server_type: server_type
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        cpu: format!("{cores} CPU"),
        memory: format!("{memory} GB"),
        disk: format!("{disk} GB"),
        datacenter: value
            .pointer("/datacenter/name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        image: value
            .pointer("/image/description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    }
}

pub fn toggle_favorite(data_dir: &Path, server_id: &str) -> Result<HetznerState, String> {
    let mut state = load_state(data_dir);
    let Some(project_id) = state.active_project_id.clone() else {
        return Err("No Hetzner project is selected.".to_string());
    };
    let favorites = state.favorites.entry(project_id).or_default();
    if let Some(index) = favorites.iter().position(|id| id == server_id) {
        favorites.remove(index);
    } else {
        favorites.push(server_id.to_string());
    }
    save_state(data_dir, &state)?;
    Ok(state)
}

pub fn is_favorite(state: &HetznerState, server_id: &str) -> bool {
    state
        .active_project_id
        .as_ref()
        .and_then(|project_id| state.favorites.get(project_id))
        .is_some_and(|ids| ids.iter().any(|id| id == server_id))
}

pub fn server_action(data_dir: &Path, server_id: &str, action: &str) -> Result<(), String> {
    let state = load_state(data_dir);
    let Some(active) = state.active_project_id.as_deref() else {
        return Err("No Hetzner project is selected.".to_string());
    };
    let Some(project) = state.projects.iter().find(|project| project.id == active) else {
        return Err("Hetzner project was not found.".to_string());
    };
    let token = project_token(data_dir, project)?;
    let client = http_client(data_dir)?;
    let url = format!("{}/v1/servers/{server_id}/actions/{action}", api_base());
    let response = client
        .post(&url)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .map_err(|_| "The Hetzner server action failed.".to_string())?;
    if !response.status().is_success() {
        return Err("The Hetzner server action failed.".to_string());
    }
    Ok(())
}

pub fn list_servers(data_dir: &Path) -> Result<Vec<HetznerServer>, String> {
    let state = load_state(data_dir);
    let Some(active) = state.active_project_id.as_deref() else {
        return Ok(Vec::new());
    };
    let Some(project) = state.projects.iter().find(|project| project.id == active) else {
        return Ok(Vec::new());
    };
    let token = project_token(data_dir, project)?;
    let client = http_client(data_dir)?;
    let mut servers = Vec::new();
    let mut page = 1u32;
    loop {
        let url = format!("{}/v1/servers?page={page}&per_page=50", api_base());
        let response = client
            .get(&url)
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .map_err(|_| "Hetzner servers could not be loaded.".to_string())?;
        if !response.status().is_success() {
            return Err("Hetzner servers could not be loaded.".to_string());
        }
        let body: Value = response.json().map_err(|err| err.to_string())?;
        let page_servers = body
            .get("servers")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if page_servers.is_empty() {
            break;
        }
        for server in &page_servers {
            servers.push(map_server(server));
        }
        let last_page = body
            .pointer("/meta/pagination/last_page")
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32;
        if page >= last_page {
            break;
        }
        page += 1;
    }
    Ok(servers)
}

fn unused_project_id(state: &HetznerState) -> String {
    let mut index = 1u32;
    loop {
        let id = format!("project-{index}");
        if !state.projects.iter().any(|project| project.id == id) {
            return id;
        }
        index += 1;
    }
}

pub fn add_project(data_dir: &Path, name: &str, token: &str) -> Result<HetznerState, String> {
    let name = name.trim();
    let token = token.trim();
    if name.is_empty() {
        return Err("Project name is required.".to_string());
    }
    if token.is_empty() {
        return Err("API token is required.".to_string());
    }
    let mut state = load_state(data_dir);
    let id = unused_project_id(&state);
    state.projects.push(StoredProject {
        id: id.clone(),
        name: name.to_string(),
        api_token: Some(token.to_string()),
        api_token_encrypted: None,
    });
    if state.active_project_id.is_none() {
        state.active_project_id = Some(id);
    }
    save_state(data_dir, &state)?;
    Ok(state)
}
