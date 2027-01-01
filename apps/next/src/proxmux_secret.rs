use std::fs;
use std::path::Path;

use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedSecret {
    pub ciphertext: String,
    pub salt: String,
    pub nonce: String,
}

pub fn master_key(next_dir: &Path) -> Option<String> {
    if let Ok(value) = std::env::var("NOSUCKSHELL_MASTER_KEY") {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(secret) = read_key_file(&next_dir.join("master.key")) {
        return Some(secret);
    }
    if let Some(secret) = read_key_file(&next_dir.join("nosuckshell.master.key")) {
        return Some(secret);
    }
    // Until takeover copies the secret, the old key stays in the chosen SSH directory.
    let ssh_dir = crate::hosts::ssh_directory().ok()?;
    read_key_file(&ssh_dir.join("nosuckshell.master.key"))
}

fn read_key_file(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| "The cluster password could not be protected.".to_string())?;
    Ok(key)
}

pub fn encrypt_secret(passphrase: &str, plaintext: &str) -> Result<EncryptedSecret, String> {
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let key_bytes = derive_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|_| "The cluster password could not be protected.".to_string())?;
    Ok(EncryptedSecret {
        ciphertext: B64.encode(ciphertext),
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
    })
}

pub fn decrypt_secret(passphrase: &str, secret: &EncryptedSecret) -> Result<String, String> {
    let ciphertext = B64
        .decode(&secret.ciphertext)
        .map_err(|_| "The cluster password could not be read.".to_string())?;
    let salt = B64
        .decode(&secret.salt)
        .map_err(|_| "The cluster password could not be read.".to_string())?;
    let nonce = B64
        .decode(&secret.nonce)
        .map_err(|_| "The cluster password could not be read.".to_string())?;
    if nonce.len() != 12 {
        return Err("The cluster password could not be read.".to_string());
    }
    let key_bytes = derive_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    let decrypted = cipher
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
        .map_err(|_| "The cluster password could not be read.".to_string())?;
    String::from_utf8(decrypted).map_err(|_| "The cluster password could not be read.".to_string())
}
