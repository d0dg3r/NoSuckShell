use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};

pub const ENTITY_STORE_SCHEMA_VERSION: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct HostKeyRef {
    #[serde(rename = "keyId")]
    pub key_id: String,
    pub usage: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserObject {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub username: String,
    #[serde(default, rename = "hostName")]
    pub host_name: String,
    #[serde(default, rename = "proxyJump")]
    pub proxy_jump: String,
    #[serde(default, rename = "keyRefs")]
    pub key_refs: Vec<HostKeyRef>,
    #[serde(default, rename = "tagIds")]
    pub tag_ids: Vec<String>,
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupObject {
    pub id: String,
    pub name: String,
    #[serde(default, rename = "memberUserIds")]
    pub member_user_ids: Vec<String>,
    #[serde(default, rename = "tagIds")]
    pub tag_ids: Vec<String>,
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TagObject {
    pub id: String,
    pub name: String,
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KeyKdf {
    Argon2id,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SshKeyObject {
    Path {
        id: String,
        name: String,
        #[serde(rename = "identityFilePath")]
        identity_file_path: String,
        #[serde(default, rename = "tagIds")]
        tag_ids: Vec<String>,
        #[serde(rename = "createdAt")]
        created_at: u64,
        #[serde(rename = "updatedAt")]
        updated_at: u64,
    },
    Encrypted {
        id: String,
        name: String,
        ciphertext: String,
        kdf: KeyKdf,
        salt: String,
        nonce: String,
        fingerprint: String,
        #[serde(rename = "publicKey", default)]
        public_key: String,
        #[serde(default, rename = "tagIds")]
        tag_ids: Vec<String>,
        #[serde(rename = "createdAt")]
        created_at: u64,
        #[serde(rename = "updatedAt")]
        updated_at: u64,
    },
}

impl SshKeyObject {
    pub fn id(&self) -> &str {
        match self {
            SshKeyObject::Path { id, .. } | SshKeyObject::Encrypted { id, .. } => id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            SshKeyObject::Path { name, .. } | SshKeyObject::Encrypted { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct HostBinding {
    #[serde(rename = "userId", default)]
    pub user_id: Option<String>,
    #[serde(default, rename = "groupIds")]
    pub group_ids: Vec<String>,
    #[serde(default, rename = "tagIds")]
    pub tag_ids: Vec<String>,
    #[serde(default, rename = "keyRefs")]
    pub key_refs: Vec<HostKeyRef>,
    #[serde(default, rename = "proxyJump")]
    pub proxy_jump: String,
    #[serde(default, rename = "legacyUser")]
    pub legacy_user: String,
    #[serde(default, rename = "legacyTags")]
    pub legacy_tags: Vec<String>,
    #[serde(default, rename = "legacyIdentityFile")]
    pub legacy_identity_file: String,
    #[serde(default, rename = "legacyProxyJump")]
    pub legacy_proxy_jump: String,
    #[serde(default, rename = "legacyProxyCommand")]
    pub legacy_proxy_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntityStore {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
    #[serde(default)]
    pub users: HashMap<String, UserObject>,
    #[serde(default)]
    pub groups: HashMap<String, GroupObject>,
    #[serde(default)]
    pub keys: HashMap<String, SshKeyObject>,
    #[serde(default)]
    pub tags: HashMap<String, TagObject>,
    #[serde(default, rename = "hostBindings")]
    pub host_bindings: HashMap<String, HostBinding>,
}

impl Default for EntityStore {
    fn default() -> Self {
        Self {
            schema_version: ENTITY_STORE_SCHEMA_VERSION,
            updated_at: 0,
            users: HashMap::new(),
            groups: HashMap::new(),
            keys: HashMap::new(),
            tags: HashMap::new(),
            host_bindings: HashMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct IdentityView {
    pub store: EntityStore,
    pub error: Option<String>,
}

pub fn next_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .expect("data local directory")
        .join("NoSuckShell Next")
}

pub fn store_path() -> PathBuf {
    next_data_dir().join("nosuckshell.store.v1.json")
}

pub fn load_identity_view() -> IdentityView {
    match load_store() {
        Ok(store) => IdentityView { store, error: None },
        Err(error) => IdentityView {
            store: EntityStore::default(),
            error: Some(error),
        },
    }
}

pub fn clear_runtime_keys() {
    let dir = next_data_dir().join("runtime").join("keys");
    let _ = fs::remove_dir_all(dir);
}

pub fn key_is_unlocked(key_id: &str) -> bool {
    runtime_key_path(key_id).is_some_and(|path| path.is_file())
}

pub fn unlock_key(name: &str, passphrase: &str) -> Result<(), String> {
    let store = load_store()?;
    let key = store
        .keys
        .values()
        .find(|key| key.name() == name.trim())
        .ok_or_else(|| "The selected key was not found.".to_string())?;
    let SshKeyObject::Encrypted {
        id,
        ciphertext,
        salt,
        nonce,
        ..
    } = key
    else {
        return Err("Only an encrypted key can be unlocked.".to_string());
    };
    let secret = unlock_secret(passphrase)?;
    let plaintext = decrypt_string(&secret, ciphertext, salt, nonce)?;
    write_runtime_key(id, &plaintext)
}

pub fn lock_key(name: &str) -> Result<(), String> {
    let store = load_store()?;
    let key = store
        .keys
        .values()
        .find(|key| key.name() == name.trim())
        .ok_or_else(|| "The selected key was not found.".to_string())?;
    if let Some(path) = runtime_key_path(key.id()) {
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|_| "The runtime key could not be removed.".to_string())?;
        }
    }
    Ok(())
}

fn write_runtime_key(key_id: &str, plaintext: &str) -> Result<(), String> {
    let path = runtime_key_path(key_id)
        .ok_or_else(|| "The runtime key could not be written.".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| "The runtime key could not be written.".to_string())?;
        restrict_dir_user_only(parent)?;
    }
    fs::write(&path, plaintext).map_err(|_| "The runtime key could not be written.".to_string())?;
    restrict_user_only(&path)?;
    Ok(())
}

fn decrypt_string(
    passphrase: &str,
    ciphertext_b64: &str,
    salt_b64: &str,
    nonce_b64: &str,
) -> Result<String, String> {
    let ciphertext = B64
        .decode(ciphertext_b64)
        .map_err(|_| "The key could not be unlocked.".to_string())?;
    let salt = B64
        .decode(salt_b64)
        .map_err(|_| "The key could not be unlocked.".to_string())?;
    let nonce = B64
        .decode(nonce_b64)
        .map_err(|_| "The key could not be unlocked.".to_string())?;
    if nonce.len() != 12 {
        return Err("The key could not be unlocked.".to_string());
    }
    let key_bytes =
        derive_key(passphrase, &salt).map_err(|_| "The key could not be unlocked.".to_string())?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    let decrypted = cipher
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
        .map_err(|_| "The key could not be unlocked.".to_string())?;
    String::from_utf8(decrypted).map_err(|_| "The key could not be unlocked.".to_string())
}

pub fn load_store() -> Result<EntityStore, String> {
    let path = store_path();
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|_| "The Identity Store could not be read.".to_string()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(EntityStore::default()),
        Err(_) => Err("The Identity Store could not be read.".to_string()),
    }
}

pub fn save_store(store: &EntityStore) -> Result<(), String> {
    let dir = next_data_dir();
    fs::create_dir_all(&dir).map_err(|_| "The Identity Store could not be written.".to_string())?;
    let mut next = store.clone();
    next.schema_version = ENTITY_STORE_SCHEMA_VERSION;
    next.updated_at = now_unix();
    let raw = serde_json::to_string_pretty(&next)
        .map_err(|_| "The Identity Store could not be written.".to_string())?;
    let path = store_path();
    fs::write(&path, raw).map_err(|_| "The Identity Store could not be written.".to_string())?;
    restrict_user_only(&path)?;
    Ok(())
}

pub fn save_user_fields(
    existing_id: Option<&str>,
    name: &str,
    username: &str,
    host_name: &str,
    proxy_jump: &str,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A display name is required.".to_string());
    }
    let mut store = load_store()?;
    let ts = now_unix();
    let (id, created_at, key_refs, tag_ids) = if let Some(existing_id) = existing_id {
        let current = store
            .users
            .get(existing_id)
            .ok_or_else(|| "The selected user was not found.".to_string())?;
        (
            current.id.clone(),
            current.created_at,
            current.key_refs.clone(),
            current.tag_ids.clone(),
        )
    } else {
        (unique_id(&store.users, name), ts, Vec::new(), Vec::new())
    };
    store.users.insert(
        id.clone(),
        UserObject {
            id,
            name: name.to_string(),
            username: username.trim().to_string(),
            host_name: host_name.trim().to_string(),
            proxy_jump: proxy_jump.trim().to_string(),
            key_refs,
            tag_ids,
            created_at,
            updated_at: ts,
        },
    );
    save_store(&store)
}

pub fn delete_user(id: &str) -> Result<(), String> {
    let mut store = load_store()?;
    store.users.remove(id);
    for group in store.groups.values_mut() {
        group.member_user_ids.retain(|member| member != id);
    }
    for binding in store.host_bindings.values_mut() {
        if binding.user_id.as_deref() == Some(id) {
            binding.user_id = None;
        }
    }
    save_store(&store)
}

pub fn save_group(existing_id: Option<&str>, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A group name is required.".to_string());
    }
    let mut store = load_store()?;
    let ts = now_unix();
    let (id, created_at, member_user_ids, tag_ids) = if let Some(existing_id) = existing_id {
        let current = store
            .groups
            .get(existing_id)
            .ok_or_else(|| "The selected group was not found.".to_string())?;
        (
            current.id.clone(),
            current.created_at,
            current.member_user_ids.clone(),
            current.tag_ids.clone(),
        )
    } else {
        (
            unique_map_id(&store.groups, name),
            ts,
            Vec::new(),
            Vec::new(),
        )
    };
    store.groups.insert(
        id.clone(),
        GroupObject {
            id,
            name: name.to_string(),
            member_user_ids,
            tag_ids,
            created_at,
            updated_at: ts,
        },
    );
    save_store(&store)
}

pub fn delete_group(id: &str) -> Result<(), String> {
    let mut store = load_store()?;
    store.groups.remove(id);
    for binding in store.host_bindings.values_mut() {
        binding.group_ids.retain(|group_id| group_id != id);
    }
    save_store(&store)
}

pub fn save_tag(existing_id: Option<&str>, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A tag name is required.".to_string());
    }
    let mut store = load_store()?;
    let ts = now_unix();
    let (id, created_at) = if let Some(existing_id) = existing_id {
        let current = store
            .tags
            .get(existing_id)
            .ok_or_else(|| "The selected tag was not found.".to_string())?;
        (current.id.clone(), current.created_at)
    } else {
        (unique_map_id(&store.tags, name), ts)
    };
    store.tags.insert(
        id.clone(),
        TagObject {
            id,
            name: name.to_string(),
            created_at,
            updated_at: ts,
        },
    );
    save_store(&store)
}

pub fn delete_tag(id: &str) -> Result<(), String> {
    let mut store = load_store()?;
    store.tags.remove(id);
    for user in store.users.values_mut() {
        user.tag_ids.retain(|tag_id| tag_id != id);
    }
    for group in store.groups.values_mut() {
        group.tag_ids.retain(|tag_id| tag_id != id);
    }
    for key in store.keys.values_mut() {
        match key {
            SshKeyObject::Path { tag_ids, .. } | SshKeyObject::Encrypted { tag_ids, .. } => {
                tag_ids.retain(|tag_id| tag_id != id);
            }
        }
    }
    for binding in store.host_bindings.values_mut() {
        binding.tag_ids.retain(|tag_id| tag_id != id);
    }
    save_store(&store)
}

pub fn update_key(id: &str, name: &str, identity_file_path: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A key name is required.".to_string());
    }
    let mut store = load_store()?;
    let ts = now_unix();
    let Some(key) = store.keys.get_mut(id) else {
        return Err("The selected key was not found.".to_string());
    };
    match key {
        SshKeyObject::Path {
            name: key_name,
            identity_file_path: path,
            updated_at,
            ..
        } => {
            let identity_file_path = identity_file_path.trim();
            if identity_file_path.is_empty() {
                return Err("An identity file path is required.".to_string());
            }
            *key_name = name.to_string();
            *path = identity_file_path.to_string();
            *updated_at = ts;
        }
        SshKeyObject::Encrypted {
            name: key_name,
            updated_at,
            ..
        } => {
            *key_name = name.to_string();
            *updated_at = ts;
        }
    }
    save_store(&store)
}

pub fn delete_key(id: &str) -> Result<(), String> {
    let mut store = load_store()?;
    store.keys.remove(id);
    for user in store.users.values_mut() {
        user.key_refs.retain(|entry| entry.key_id != id);
    }
    for binding in store.host_bindings.values_mut() {
        binding.key_refs.retain(|entry| entry.key_id != id);
    }
    if let Some(path) = runtime_key_path(id) {
        let _ = fs::remove_file(path);
    }
    save_store(&store)
}

pub fn save_path_key(name: &str, identity_file_path: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A key name is required.".to_string());
    }
    let identity_file_path = identity_file_path.trim();
    if identity_file_path.is_empty() {
        return Err("An identity file path is required.".to_string());
    }
    let mut store = load_store()?;
    let id = unique_key_id(&store.keys, name);
    let ts = now_unix();
    store.keys.insert(
        id.clone(),
        SshKeyObject::Path {
            id,
            name: name.to_string(),
            identity_file_path: identity_file_path.to_string(),
            tag_ids: Vec::new(),
            created_at: ts,
            updated_at: ts,
        },
    );
    save_store(&store)
}

pub fn save_encrypted_key(
    name: &str,
    private_key: &str,
    public_key: &str,
    passphrase: &str,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A key name is required.".to_string());
    }
    let private_key = private_key.trim();
    if private_key.is_empty() {
        return Err("Private key material is required.".to_string());
    }
    let secret = unlock_secret(passphrase)?;
    let (ciphertext, salt, nonce) = encrypt_string(&secret, private_key)?;
    let mut store = load_store()?;
    let id = unique_key_id(&store.keys, name);
    let ts = now_unix();
    store.keys.insert(
        id.clone(),
        SshKeyObject::Encrypted {
            id,
            name: name.to_string(),
            ciphertext,
            kdf: KeyKdf::Argon2id,
            salt,
            nonce,
            fingerprint: String::new(),
            public_key: public_key.trim().to_string(),
            tag_ids: Vec::new(),
            created_at: ts,
            updated_at: ts,
        },
    );
    save_store(&store)
}

fn unlock_secret(passphrase: &str) -> Result<String, String> {
    let passphrase = passphrase.trim();
    if !passphrase.is_empty() {
        return Ok(passphrase.to_string());
    }
    master_key_secret().ok_or_else(|| "A passphrase or the master key is required.".to_string())
}

fn master_key_secret() -> Option<String> {
    if let Ok(value) = std::env::var("NOSUCKSHELL_MASTER_KEY") {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(secret) = read_master_key_file(&next_data_dir().join("nosuckshell.master.key")) {
        return Some(secret);
    }
    let ssh_dir = crate::hosts::chosen_ssh_directory().ok()?;
    read_master_key_file(&ssh_dir.join("nosuckshell.master.key"))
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

fn encrypt_string(passphrase: &str, plaintext: &str) -> Result<(String, String, String), String> {
    let salt = random_bytes::<16>();
    let nonce = random_bytes::<12>();
    let key_bytes = derive_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|_| "The key could not be encrypted.".to_string())?;
    Ok((B64.encode(ciphertext), B64.encode(salt), B64.encode(nonce)))
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let mut key = [0_u8; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| "The key could not be encrypted.".to_string())?;
    Ok(key)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0_u8; N];
    for byte in &mut bytes {
        *byte = rand::random();
    }
    bytes
}

pub fn save_host_binding(
    alias: &str,
    user_name: &str,
    primary_key_name: &str,
    proxy_jump: &str,
    proxy_command: &str,
) -> Result<(), String> {
    let alias = alias.trim();
    if alias.is_empty() {
        return Err("A host alias is required.".to_string());
    }
    let hosts = crate::hosts::load_host_list();
    if hosts.error.is_some() {
        return Err("The SSH config could not be read.".to_string());
    }
    if !hosts.hosts.iter().any(|host| host.alias == alias) {
        return Err(
            "A host binding belongs only to an alias already in the SSH config.".to_string(),
        );
    }
    let mut store = load_store()?;
    let user_id = {
        let user_name = user_name.trim();
        if user_name.is_empty() {
            None
        } else {
            Some(
                store
                    .users
                    .values()
                    .find(|user| user.name == user_name)
                    .map(|user| user.id.clone())
                    .ok_or_else(|| "The selected user was not found.".to_string())?,
            )
        }
    };
    let mut key_refs = Vec::new();
    let primary_key_name = primary_key_name.trim();
    if !primary_key_name.is_empty() {
        let key_id = store
            .keys
            .values()
            .find(|key| key.name() == primary_key_name)
            .map(|key| key.id().to_string())
            .ok_or_else(|| "The selected key was not found.".to_string())?;
        key_refs.push(HostKeyRef {
            key_id,
            usage: "primary".to_string(),
        });
    }
    let mut binding = store.host_bindings.remove(alias).unwrap_or_default();
    binding.user_id = user_id;
    if !primary_key_name.is_empty() || binding.key_refs.is_empty() {
        binding.key_refs = key_refs;
    } else {
        binding.key_refs.clear();
    }
    binding.proxy_jump = proxy_jump.trim().to_string();
    binding.legacy_proxy_command = proxy_command.trim().to_string();
    store.host_bindings.insert(alias.to_string(), binding);
    save_store(&store)
}

pub fn delete_host_binding(alias: &str) -> Result<(), String> {
    let mut store = load_store()?;
    store.host_bindings.remove(alias.trim());
    save_store(&store)
}

fn unique_key_id(existing: &HashMap<String, SshKeyObject>, name: &str) -> String {
    let base = normalize_id(name);
    if !existing.contains_key(&base) {
        return base;
    }
    let mut index = 2;
    loop {
        let candidate = format!("{base}-{index}");
        if !existing.contains_key(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn unique_id(existing: &HashMap<String, UserObject>, name: &str) -> String {
    unique_map_id(existing, name)
}

fn unique_map_id<T>(existing: &HashMap<String, T>, name: &str) -> String {
    let base = normalize_id(name);
    if !existing.contains_key(&base) {
        return base;
    }
    let mut index = 2;
    loop {
        let candidate = format!("{base}-{index}");
        if !existing.contains_key(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn normalize_id(input: &str) -> String {
    let mut out = String::new();
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        format!("user-{}", now_unix())
    } else {
        trimmed
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionOverrides {
    pub user: Option<String>,
    pub host_name: Option<String>,
    pub identity_file: Option<String>,
    pub identities_only: bool,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub missing_link: Option<String>,
}

pub fn resolve_session(alias: &str) -> Result<SessionOverrides, String> {
    let store = load_store()?;
    let Some(binding) = store.host_bindings.get(alias) else {
        return Ok(SessionOverrides::default());
    };
    let mut overrides = SessionOverrides::default();
    let mut missing = Vec::new();

    let linked_user = match binding.user_id.as_deref() {
        Some(user_id) if !user_id.is_empty() => match store.users.get(user_id) {
            Some(user) => Some(user),
            None => {
                missing.push("The host binding points at a missing user.".to_string());
                None
            }
        },
        _ => None,
    };

    if let Some(user) = linked_user {
        if !user.username.trim().is_empty() {
            overrides.user = Some(user.username.trim().to_string());
        }
        if !user.host_name.trim().is_empty() {
            overrides.host_name = Some(user.host_name.trim().to_string());
        }
    } else if !binding.legacy_user.trim().is_empty() {
        overrides.user = Some(binding.legacy_user.trim().to_string());
    }

    let binding_jump = first_nonempty(&[&binding.proxy_jump, &binding.legacy_proxy_jump]);
    let user_jump = linked_user
        .map(|user| user.proxy_jump.trim().to_string())
        .filter(|value| !value.is_empty());
    let store_jump = binding_jump.or(user_jump);
    let store_command = first_nonempty(&[&binding.legacy_proxy_command]);
    if let Some(jump) = store_jump {
        overrides.proxy_jump = Some(jump);
    } else if let Some(command) = store_command {
        overrides.proxy_command = Some(command);
    }

    match selected_key_ref(binding, linked_user) {
        Some(key_id) => match store.keys.get(&key_id) {
            Some(SshKeyObject::Path {
                identity_file_path, ..
            }) if !identity_file_path.trim().is_empty() => {
                overrides.identity_file = Some(identity_file_path.trim().to_string());
                overrides.identities_only = true;
            }
            Some(SshKeyObject::Encrypted { id, name, .. }) => {
                if let Some(path) = runtime_key_path(id) {
                    if path.is_file() {
                        overrides.identity_file = Some(path.to_string_lossy().into_owned());
                        overrides.identities_only = true;
                    } else {
                        return Err(format!("The key \"{name}\" must be unlocked."));
                    }
                } else {
                    return Err(format!("The key \"{name}\" must be unlocked."));
                }
            }
            Some(_) => {}
            None => missing.push("The host binding points at a missing key.".to_string()),
        },
        None if !binding.legacy_identity_file.trim().is_empty() => {
            overrides.identity_file = Some(binding.legacy_identity_file.trim().to_string());
            overrides.identities_only = true;
        }
        None => {}
    }

    if !missing.is_empty() {
        overrides.missing_link = Some(missing.join(" "));
    }
    Ok(overrides)
}

fn selected_key_ref(binding: &HostBinding, user: Option<&UserObject>) -> Option<String> {
    primary_or_first(&binding.key_refs)
        .or_else(|| user.and_then(|user| primary_or_first(&user.key_refs)))
}

fn primary_or_first(refs: &[HostKeyRef]) -> Option<String> {
    refs.iter()
        .find(|entry| entry.usage == "primary")
        .or_else(|| refs.first())
        .map(|entry| entry.key_id.clone())
        .filter(|id| !id.is_empty())
}

fn first_nonempty(values: &[&str]) -> Option<String> {
    values
        .iter()
        .map(|value| value.trim())
        .find(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn runtime_key_path(key_id: &str) -> Option<PathBuf> {
    Some(
        next_data_dir()
            .join("runtime")
            .join("keys")
            .join(format!("{}.pem", normalize_id(key_id))),
    )
}

fn restrict_dir_user_only(path: &Path) -> Result<(), String> {
    #[cfg(not(unix))]
    let _ = path;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|_| "The runtime key could not be written.".to_string())?
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(path, permissions)
            .map_err(|_| "The runtime key could not be written.".to_string())?;
    }
    Ok(())
}

fn restrict_user_only(path: &Path) -> Result<(), String> {
    #[cfg(not(unix))]
    let _ = path;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|_| "The Identity Store could not be written.".to_string())?
            .permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(path, permissions)
            .map_err(|_| "The Identity Store could not be written.".to_string())?;
    }
    Ok(())
}
