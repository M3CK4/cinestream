//! Local account backend.
//!
//! The combined CineStream app runs fully offline (no hosted worker is
//! configured), but Login / Register still need to work — watch history,
//! Continue Watching, the Library and the anime catalog are all gated behind
//! `app.user`. This module provides a small account database that lives ON
//! the device (desktop AND Android), backed by a single JSON file in the
//! app-data directory:
//!
//!     Windows:  %APPDATA%/com.cinestream.app/accounts.json
//!     Linux:    ~/.local/share/com.cinestream.app/accounts.json
//!     Android:  app-private storage (same app_data_dir API)
//!
//! It stores users (salted, iterated SHA-256 password digests) and Bearer
//! tokens. The frontend routes /api/login, /api/register, /api/me and
//! /api/logout to these commands when no remote API base is configured, and
//! namespaces its per-user localStorage stores by account name, so every
//! profile on the device keeps its own library and history.
//!
//! Deliberately dependency-light: `sha2` is pure Rust (compiles everywhere,
//! including Android NDK) and the database is a plain JSON file with atomic
//! writes — no SQLite build step, no platform quirks.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

/// Password digest stretching rounds. A single SHA-256 pass is instant;
/// iterating 20k times costs a few milliseconds on a phone and makes
/// brute-forcing the JSON file materially harder.
const HASH_ITERATIONS: u32 = 20_000;
/// Login sessions expire after 30 days (local device token).
const TOKEN_TTL_SECS: u64 = 30 * 24 * 60 * 60;

#[derive(Serialize, Deserialize, Clone)]
struct UserRecord {
    username: String,
    salt: String,
    hash: String,
    created_at: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct TokenRecord {
    username: String,
    created_at: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct AccountDb {
    users: Vec<UserRecord>,
    #[serde(default)]
    tokens: std::collections::HashMap<String, TokenRecord>,
}

impl AccountDb {
    fn find_user(&self, username: &str) -> Option<&UserRecord> {
        let lower = username.to_lowercase();
        self.users
            .iter()
            .find(|user| user.username.to_lowercase() == lower)
    }

    fn prune_expired_tokens(&mut self) {
        let now = now_secs();
        self.tokens
            .retain(|_, token| now.saturating_sub(token.created_at) < TOKEN_TTL_SECS);
    }
}

/// Managed state holding the database file path plus the parsed database.
/// When the app-data directory is unavailable the store degrades to an
/// in-memory database (accounts work for the current run only) instead of
/// failing every auth command.
pub struct AccountStore {
    path: Option<PathBuf>,
    db: Mutex<AccountDb>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

impl AccountStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        let db = path
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str::<AccountDb>(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            db: Mutex::new(db),
        }
    }

    fn save(&self, db: &AccountDb) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(()); // in-memory fallback: nothing to persist
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let raw = serde_json::to_string_pretty(db).map_err(|error| error.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, raw).map_err(|error| error.to_string())?;
        // Atomic-ish swap: readers either see the old or the new file.
        fs::rename(&tmp, path).map_err(|error| error.to_string())?;
        Ok(())
    }
}

static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Non-cryptographic but unpredictable-enough token material for a purely
/// local, single-user-at-a-time app: wall clock (secs + nanos), process id,
/// a monotonic counter and a per-call seed mixed through SHA-256.
fn entropy_hex(seed: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(now_secs().to_be_bytes());
    hasher.update(nanos.to_be_bytes());
    hasher.update(std::process::id().to_be_bytes());
    hasher.update(ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed).to_be_bytes());
    hasher.update(seed.as_bytes());
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hash_password(password: &str, salt: &str) -> String {
    let mut digest = {
        let mut hasher = Sha256::new();
        hasher.update(salt.as_bytes());
        hasher.update(b"::cinestream-v1::");
        hasher.update(password.as_bytes());
        hasher.finalize()
    };
    for _ in 1..HASH_ITERATIONS {
        let mut hasher = Sha256::new();
        hasher.update(&digest);
        hasher.update(salt.as_bytes());
        digest = hasher.finalize();
    }
    hex(&digest)
}

fn validate_username(username: &str) -> Result<(), &'static str> {
    let len = username.chars().count();
    if !(3..=30).contains(&len) {
        return Err("Username must be 3-30 characters long.");
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err("Username can only contain letters, numbers and underscores.");
    }
    Ok(())
}

fn validate_password(password: &str) -> Result<(), &'static str> {
    let len = password.chars().count();
    if len < 6 {
        return Err("Password must be at least 6 characters long.");
    }
    if len > 128 {
        return Err("Password must be at most 128 characters long.");
    }
    Ok(())
}

/// The frontend expects HTTP-shaped payloads (`d.success`, `d.error`, `d.user`)
/// because the same code path serves the remote worker API, so validation
/// failures resolve to Ok(success: false) instead of a rejected promise.
fn auth_fail(message: &str) -> serde_json::Value {
    serde_json::json!({ "success": false, "error": message })
}

fn public_user(user: &UserRecord) -> serde_json::Value {
    serde_json::json!({ "username": user.username, "guest": false })
}

fn issue_token(db: &mut AccountDb, username: &str) -> String {
    let token = format!("cs_{}", entropy_hex(username));
    db.tokens.insert(
        token.clone(),
        TokenRecord {
            username: username.to_string(),
            created_at: now_secs(),
        },
    );
    token
}

fn resolve_token(db: &AccountDb, token: &str) -> Option<String> {
    let now = now_secs();
    db.tokens.get(token).and_then(|record| {
        if now.saturating_sub(record.created_at) < TOKEN_TTL_SECS {
            Some(record.username.clone())
        } else {
            None
        }
    })
}

#[tauri::command]
pub fn auth_register(
    app: tauri::AppHandle,
    username: String,
    password: String,
) -> Result<serde_json::Value, String> {
    let store = app.state::<AccountStore>();
    let username = username.trim().to_string();
    if let Err(message) = validate_username(&username) {
        return Ok(auth_fail(message));
    }
    if let Err(message) = validate_password(&password) {
        return Ok(auth_fail(message));
    }
    let mut db = store
        .db
        .lock()
        .map_err(|_| "Account store is unavailable.".to_string())?;
    db.prune_expired_tokens();
    if db.find_user(&username).is_some() {
        return Ok(auth_fail("That username is already taken on this device."));
    }
    let salt = entropy_hex(&username);
    let token = issue_token(&mut db, &username);
    db.users.push(UserRecord {
        username: username.clone(),
        salt: salt.clone(),
        hash: hash_password(&password, &salt),
        created_at: now_secs(),
    });
    store.save(&db)?;
    Ok(serde_json::json!({
        "success": true,
        "token": token,
        "user": { "username": username, "guest": false }
    }))
}

#[tauri::command]
pub fn auth_login(
    app: tauri::AppHandle,
    username: String,
    password: String,
) -> Result<serde_json::Value, String> {
    let store = app.state::<AccountStore>();
    let username = username.trim().to_string();
    let mut db = store
        .db
        .lock()
        .map_err(|_| "Account store is unavailable.".to_string())?;
    db.prune_expired_tokens();
    let Some(user) = db.find_user(&username).cloned() else {
        return Ok(auth_fail("No account with that username on this device."));
    };
    if hash_password(&password, &user.salt) != user.hash {
        return Ok(auth_fail("Wrong password for that account."));
    }
    let token = issue_token(&mut db, &user.username);
    store.save(&db)?;
    Ok(serde_json::json!({
        "success": true,
        "token": token,
        "user": public_user(&user)
    }))
}

/// Called on every app start (`/api/me`): validates the stored Bearer token
/// and restores the session, or reports the stored username as expired.
#[tauri::command]
pub fn auth_me(app: tauri::AppHandle, token: String) -> Result<serde_json::Value, String> {
    let store = app.state::<AccountStore>();
    let db = store
        .db
        .lock()
        .map_err(|_| "Account store is unavailable.".to_string())?;
    match resolve_token(&db, &token) {
        Some(username) => Ok(serde_json::json!({
            "success": true,
            "user": { "username": username, "guest": false }
        })),
        None => Ok(auth_fail("Session expired — please log in again.")),
    }
}

/// Long-lived session mirror (`session.json`, next to accounts.json).
///
/// The WebView's `localStorage` is the primary token store, but Android can
/// lose it (WebView storage cleared by the system, "Free up space", WebView
/// updates). When that happens the app came back as Guest on every start.
/// These commands keep a second copy of the active session on the Rust side
/// so the login survives even a wiped WebView storage.
#[derive(Serialize, Deserialize, Clone)]
pub struct SessionRecord {
    pub token: String,
    pub username: String,
    pub saved_at: u64,
}

fn session_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join("session.json"))
}

#[tauri::command]
pub fn session_save(
    app: tauri::AppHandle,
    token: String,
    username: String,
) -> Result<(), String> {
    let Some(path) = session_path(&app) else { return Ok(()) };
    if token.is_empty() {
        return session_clear(app);
    }
    let record = SessionRecord {
        token,
        username,
        saved_at: now_secs(),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let raw = serde_json::to_string(&record).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, raw).map_err(|error| error.to_string())?;
    fs::rename(&tmp, path).map_err(|error| error.to_string())?;
    Ok(())
}

/// Returns the persisted session, or `null` when none is stored.
#[tauri::command]
pub fn session_load(app: tauri::AppHandle) -> Result<Option<SessionRecord>, String> {
    let Some(path) = session_path(&app) else { return Ok(None) };
    let Ok(raw) = fs::read_to_string(&path) else { return Ok(None) };
    let Ok(record) = serde_json::from_str::<SessionRecord>(&raw) else {
        // Corrupt file: drop it so a later save starts fresh.
        let _ = fs::remove_file(&path);
        return Ok(None);
    };
    // Sessions older than the token TTL are worthless — treat them as absent.
    if now_secs().saturating_sub(record.saved_at) > TOKEN_TTL_SECS {
        let _ = fs::remove_file(&path);
        return Ok(None);
    }
    Ok(Some(record))
}

#[tauri::command]
pub fn session_clear(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(path) = session_path(&app) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

#[tauri::command]
pub fn auth_logout(app: tauri::AppHandle, token: String) -> Result<serde_json::Value, String> {
    let store = app.state::<AccountStore>();
    let mut db = store
        .db
        .lock()
        .map_err(|_| "Account store is unavailable.".to_string())?;
    if db.tokens.remove(&token).is_some() {
        store.save(&db)?;
    }
    let _ = session_clear(app.clone());
    Ok(serde_json::json!({ "success": true }))
}
