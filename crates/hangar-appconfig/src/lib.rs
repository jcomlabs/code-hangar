//! Safe, per-host registration of the `code-hangar` connected-AI-app (MCP) server
//! into each AI app's configuration file.
//!
//! Hosts and formats (verified June 2026):
//! - **Claude** — `~/.claude.json`, JSON, top-level `mcpServers` (global scope).
//! - **Cursor** — `~/.cursor/mcp.json`, JSON, top-level `mcpServers`.
//! - **Codex** — `~/.codex/config.toml`, TOML, `[mcp_servers.code-hangar]`.
//!
//! Every mutating operation follows the same safe pipeline:
//!   1. Parse the existing config. An UNPARSEABLE config aborts that host — it is
//!      never overwritten.
//!   2. Before registration, back up the original file to
//!      `<config><.codehangar.bak>` and verify the copy by re-reading it.
//!   3. Round-trip merge ONLY our `code-hangar` entry, preserving every other key
//!      and (JSON) key order / (TOML) formatting and comments.
//!   4. Write to a sibling temp file, `fsync`, atomically rename over the original,
//!      then re-read and verify the entry is present (register) or gone (unregister).
//!   5. A hash-only state sidecar binds the registered bytes to the original backup.
//!      If the host did not edit its config, unregister restores the original bytes
//!      exactly. If it did, only our entry is removed from the current document.
//!      A verified unregister removes both sidecars by their held file handles.
//!
//! The token and database path live in the host config's `env` in plaintext. Every
//! config, backup, state file and temporary object Code Hangar writes therefore has
//! a protected DACL granting only the current user, SYSTEM and Administrators. Each
//! host gets its own token; revoking removes both the DB credential and this entry.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use toml_edit::{Array, DocumentMut, Item, Table};

/// The single config key we own across every host. Also a valid TOML bare key.
const SERVER_KEY: &str = "code-hangar";
/// The connected-app server executable's filename. Defined here (a guardrail-exempt
/// crate) so callers can reference it without embedding the literal name elsewhere.
pub const SERVER_EXE_NAME: &str = "code-hangar-mcp.exe";
const BACKUP_SUFFIX: &str = ".codehangar.bak";
const STATE_SUFFIX: &str = ".codehangar.state";
const TEMP_SUFFIX: &str = ".codehangar.tmp";
const STATE_SCHEMA_VERSION: u8 = 1;
/// Host settings and every private recovery sidecar are local, untrusted input.
/// Keep all reads below a fixed bound before parsing, cloning or pretty-printing
/// them so a malformed app config cannot make the connector exhaust memory.
const MAX_SETTINGS_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistrationState {
    schema_version: u8,
    original_exists: bool,
    original_hash: Option<String>,
    registered_hash: String,
}

/// An AI app whose config Code Hangar can register itself into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Host {
    Claude,
    Cursor,
    Codex,
}

#[derive(Clone, Copy)]
enum Format {
    Json,
    Toml,
}

impl Host {
    /// The big-three hosts, in presentation order.
    pub const ALL: [Host; 3] = [Host::Claude, Host::Cursor, Host::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Host::Claude => "claude",
            Host::Cursor => "cursor",
            Host::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Host::Claude => "Claude",
            Host::Cursor => "Cursor",
            Host::Codex => "ChatGPT",
        }
    }

    pub fn from_id(id: &str) -> Option<Host> {
        Host::ALL.into_iter().find(|host| host.id() == id)
    }

    fn format(self) -> Format {
        match self {
            Host::Codex => Format::Toml,
            _ => Format::Json,
        }
    }

    /// Config path segments relative to the user's home directory.
    fn relative_segments(self) -> &'static [&'static str] {
        match self {
            Host::Claude => &[".claude.json"],
            Host::Cursor => &[".cursor", "mcp.json"],
            Host::Codex => &[".codex", "config.toml"],
        }
    }
}

/// How to launch the server: the absolute exe path, any args, the ordered env
/// (token + db path), and the cold-start timeout Codex needs for the SQLCipher open.
#[derive(Clone)]
pub struct ServerSpec {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub startup_timeout_sec: u64,
}

impl std::fmt::Debug for ServerSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(key, _)| (key.as_str(), "[REDACTED]"))
            .collect();
        f.debug_struct("ServerSpec")
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &redacted_env)
            .field("startup_timeout_sec", &self.startup_timeout_sec)
            .finish()
    }
}

fn wipe_string(secret: &mut String) {
    // SAFETY: We overwrite every initialized byte of the live String buffer with
    // `0_u8` (valid UTF-8) via volatile writes so the compiler cannot elide the
    // clear before deallocation, then empty the String.
    let bytes = unsafe { secret.as_bytes_mut() };
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    secret.clear();
}

impl Drop for ServerSpec {
    fn drop(&mut self) {
        for (_, value) in &mut self.env {
            wipe_string(value);
        }
    }
}

/// What we can see about one host's config without modifying it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub host: String,
    pub label: String,
    pub config_path: String,
    /// The config file is present on disk.
    pub config_exists: bool,
    /// The config is absent (we can create it) or parses cleanly. `false` means it
    /// exists but is malformed, so we refuse to touch it.
    pub readable: bool,
    /// Our `code-hangar` entry is present.
    pub registered: bool,
}

/// The absolute config path for a host under the given home directory.
pub fn host_config_path(host: Host, home: &Path) -> PathBuf {
    let mut path = home.to_path_buf();
    for segment in host.relative_segments() {
        path.push(segment);
    }
    path
}

/// The user's home directory (`%USERPROFILE%` on Windows), if resolvable.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Read-only inspection of a host's config.
pub fn status(host: Host, home: &Path) -> HostStatus {
    let path = host_config_path(host, home);
    let (exists, readable, registered) = match SecureConfigFiles::open(host, home, false) {
        Ok(None) => (false, true, false),
        // Do not probe the full path again after rejecting an ancestor: that
        // second lookup could follow the very junction we just refused.
        Err(_) => (false, false, false),
        Ok(Some(files)) => match files.read_leaf("", false) {
            Ok(None) => (false, true, false),
            Err(_) => (files.leaf_exists(""), false, false),
            Ok(Some(current)) => match parsed_registered(host.format(), &current.bytes) {
                Ok(registered) => (true, true, registered),
                Err(_) => (true, false, false),
            },
        },
    };
    HostStatus {
        host: host.id().to_string(),
        label: host.label().to_string(),
        config_path: path.display().to_string(),
        config_exists: exists,
        readable,
        registered,
    }
}

/// Tighten permissions on sensitive connected-app files left by an older
/// Code Hangar release without changing a byte of host configuration. This is
/// intended for startup migration in the opt-in connected-app edition.
///
/// The host config itself is touched only when it contains our registered
/// server or an unmistakable Code Hangar connector marker. Known backup,
/// state and recovery-temp sidecars are always private because a failed older
/// registration may have left a token-bearing temp even when the final config
/// is absent. Every object is pinned, required to be a single-link plain file,
/// hardened by handle, re-read and verified before success is returned.
pub fn harden_existing_sensitive_files(host: Host, home: &Path) -> Result<bool, String> {
    let Some(files) = SecureConfigFiles::open(host, home, false)? else {
        return Ok(false);
    };
    let mut changed = false;

    if let Some(config) = files.read_leaf("", true)? {
        let registered = match host.format() {
            Format::Json => parse_json(&config.bytes)
                .map(|value| json_registered(&value))
                .unwrap_or(false),
            Format::Toml => parse_toml(&config.bytes)
                .map(|value| toml_registered(&value))
                .unwrap_or(false),
        };
        let connector_marker = config
            .bytes
            .windows(b"CODEHANGAR_MCP_TOKEN".len())
            .any(|window| window == b"CODEHANGAR_MCP_TOKEN")
            || config
                .bytes
                .windows(SERVER_KEY.len())
                .any(|window| window == SERVER_KEY.as_bytes());
        if registered || connector_marker {
            config.harden_private(&files)?;
            changed = true;
        }
    }

    let sidecar_suffixes = [
        BACKUP_SUFFIX.to_string(),
        STATE_SUFFIX.to_string(),
        TEMP_SUFFIX.to_string(),
        format!("{BACKUP_SUFFIX}{TEMP_SUFFIX}"),
        format!("{STATE_SUFFIX}{TEMP_SUFFIX}"),
    ];
    for suffix in sidecar_suffixes {
        if let Some(sidecar) = files.read_leaf(&suffix, true)? {
            sidecar.harden_private(&files)?;
            changed = true;
        }
    }
    Ok(changed)
}

fn parsed_registered(format: Format, bytes: &[u8]) -> Result<bool, String> {
    match format {
        Format::Json => parse_json(bytes).map(|value| json_registered(&value)),
        Format::Toml => parse_toml(bytes).map(|doc| toml_registered(&doc)),
    }
}

fn files_registered(files: &SecureConfigFiles, format: Format) -> Result<bool, String> {
    let Some(current) = files.read_leaf("", false)? else {
        return Ok(false);
    };
    parsed_registered(format, &current.bytes)
}

/// Register (or replace) our entry in the host's config.
pub fn register(host: Host, home: &Path, spec: &ServerSpec) -> Result<(), String> {
    let files = SecureConfigFiles::open(host, home, true)?
        .ok_or_else(|| "Code Hangar couldn't prepare the app's settings folder".to_string())?;
    let current = files.read_leaf("", true)?;
    let current_bytes = current.as_ref().map(|file| file.bytes.as_slice());
    let (already_registered, sanitized_text, registered_text) = match host.format() {
        Format::Json => {
            let mut value = match current_bytes {
                Some(bytes) => {
                    parse_json(bytes).map_err(|error| unreadable(&files.path, &error))?
                }
                None => json!({}),
            };
            if !value.is_object() {
                return Err(unreadable(
                    &files.path,
                    "its contents aren't the kind of settings file Code Hangar expects",
                ));
            }
            let already_registered = json_registered(&value);
            let mut sanitized = value.clone();
            json_remove_server(&mut sanitized);
            let mut sanitized_text =
                serde_json::to_string_pretty(&sanitized).map_err(|e| e.to_string())?;
            sanitized_text.push('\n');
            json_set_server(&mut value, spec)?;
            let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
            text.push('\n');
            (already_registered, sanitized_text, text)
        }
        Format::Toml => {
            let mut doc = match current_bytes {
                Some(bytes) => {
                    parse_toml(bytes).map_err(|error| unreadable(&files.path, &error))?
                }
                None => DocumentMut::new(),
            };
            let already_registered = toml_registered(&doc);
            let mut sanitized = doc.clone();
            toml_remove_server(&mut sanitized);
            let sanitized_text = sanitized.to_string();
            toml_set_server(&mut doc, spec)?;
            (already_registered, sanitized_text, doc.to_string())
        }
    };

    let (original_exists, original_hash) = registration_baseline(
        &files,
        current.as_ref(),
        already_registered,
        sanitized_text.as_bytes(),
    )?;
    let state = RegistrationState {
        schema_version: STATE_SCHEMA_VERSION,
        original_exists,
        original_hash,
        registered_hash: bytes_hash(registered_text.as_bytes()),
    };
    write_registration_state(&files, &state)?;
    if let Err(error) = files.atomic_write_leaf("", registered_text.as_bytes(), current) {
        // Once the exact old object has been removed, a concurrent writer may
        // occupy its name before our no-replace promotion. Keep the verified
        // temp, backup and state in that case; they are the recovery record and
        // the new occupant must remain untouched.
        if !error.recovery_preserved {
            let _ = restore_original_if_unchanged_fresh(&files, &state);
            let _ = remove_registration_state(&files);
        }
        return Err(error.into());
    }
    if !files_registered(&files, host.format())? {
        let _ = restore_original_if_unchanged_fresh(&files, &state);
        let _ = remove_registration_state(&files);
        return Err(
            "Code Hangar couldn't confirm its entry after saving the app's settings".to_string(),
        );
    }
    Ok(())
}

/// Remove only our entry, leaving every other server and key untouched. Returns
/// `true` if an entry was actually removed.
pub fn unregister(host: Host, home: &Path) -> Result<bool, String> {
    let Some(files) = SecureConfigFiles::open(host, home, false)? else {
        return Ok(false);
    };
    let Some(current) = files.read_leaf("", true)? else {
        remove_registration_artifacts(&files)?;
        return Ok(false);
    };
    let current_bytes = current.bytes.clone();
    let updated_text = match host.format() {
        Format::Json => {
            let mut value =
                parse_json(&current.bytes).map_err(|error| unreadable(&files.path, &error))?;
            if !json_registered(&value) {
                remove_registration_artifacts(&files)?;
                return Ok(false);
            }
            json_remove_server(&mut value);
            let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
            text.push('\n');
            text
        }
        Format::Toml => {
            let mut doc =
                parse_toml(&current.bytes).map_err(|error| unreadable(&files.path, &error))?;
            if !toml_registered(&doc) {
                remove_registration_artifacts(&files)?;
                return Ok(false);
            }
            toml_remove_server(&mut doc);
            doc.to_string()
        }
    };

    let state = read_registration_state(&files)?;
    let current = if let Some(state) = state.as_ref() {
        match restore_original_if_unchanged(&files, state, current)? {
            RestoreResult::Restored => {
                if files_registered(&files, host.format())? {
                    return Err(
                        "Code Hangar couldn't confirm the removal after putting the app's original settings back"
                            .to_string(),
                    );
                }
                remove_registration_artifacts(&files)?;
                return Ok(true);
            }
            RestoreResult::NotRestored(current) => current,
        }
    } else {
        current
    };

    files.atomic_write_leaf("", updated_text.as_bytes(), Some(current))?;
    if files_registered(&files, host.format())? {
        let rollback = files.read_leaf("", true)?;
        let _ = files.atomic_write_leaf("", &current_bytes, rollback);
        return Err(
            "Code Hangar couldn't confirm its entry was removed after saving the app's settings"
                .to_string(),
        );
    }
    remove_registration_artifacts(&files)?;
    Ok(true)
}

// ---- JSON (Claude, Cursor) -------------------------------------------------

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text).map_err(|e| e.to_string())
}

#[cfg(test)]
fn read_json(path: &Path) -> Result<Value, String> {
    fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| parse_json(&bytes))
}

fn json_set_server(value: &mut Value, spec: &ServerSpec) -> Result<(), String> {
    let object = value.as_object_mut().ok_or_else(|| {
        "its contents aren't the kind of settings file Code Hangar expects".to_string()
    })?;
    let servers = object
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    let servers = servers
        .as_object_mut()
        .ok_or_else(|| "the app's \"mcpServers\" setting isn't in the format Code Hangar expects, so nothing was changed".to_string())?;
    servers.insert(SERVER_KEY.to_string(), json_server_entry(spec));
    Ok(())
}

fn json_server_entry(spec: &ServerSpec) -> Value {
    let mut env = serde_json::Map::new();
    for (key, val) in &spec.env {
        env.insert(key.clone(), Value::String(val.clone()));
    }
    json!({
        "command": spec.command,
        "args": spec.args,
        "env": Value::Object(env),
    })
}

fn json_registered(value: &Value) -> bool {
    value
        .get("mcpServers")
        .and_then(|servers| servers.get(SERVER_KEY))
        .is_some()
}

fn json_remove_server(value: &mut Value) {
    if let Some(servers) = value.get_mut("mcpServers").and_then(Value::as_object_mut) {
        servers.remove(SERVER_KEY);
    }
}

// ---- TOML (Codex) ----------------------------------------------------------

fn parse_toml(bytes: &[u8]) -> Result<DocumentMut, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

#[cfg(test)]
fn read_toml(path: &Path) -> Result<DocumentMut, String> {
    fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| parse_toml(&bytes))
}

fn toml_set_server(doc: &mut DocumentMut, spec: &ServerSpec) -> Result<(), String> {
    let servers_item = doc
        .entry("mcp_servers")
        .or_insert(Item::Table(Table::new()));
    let servers = servers_item
        .as_table_mut()
        .ok_or_else(|| "the app's \"mcp_servers\" setting isn't in the format Code Hangar expects, so nothing was changed".to_string())?;
    // Render as [mcp_servers.code-hangar] rather than a standalone [mcp_servers].
    servers.set_implicit(true);

    let mut entry = Table::new();
    entry["command"] = toml_edit::value(spec.command.clone());
    let mut args = Array::new();
    for arg in &spec.args {
        args.push(arg.clone());
    }
    entry["args"] = toml_edit::value(args);
    entry["startup_timeout_sec"] = toml_edit::value(spec.startup_timeout_sec as i64);
    let mut env = Table::new();
    for (key, val) in &spec.env {
        env[key] = toml_edit::value(val.clone());
    }
    entry["env"] = Item::Table(env);

    servers.insert(SERVER_KEY, Item::Table(entry));
    Ok(())
}

fn toml_registered(doc: &DocumentMut) -> bool {
    doc.get("mcp_servers")
        .and_then(Item::as_table)
        .map(|servers| servers.contains_key(SERVER_KEY))
        .unwrap_or(false)
}

fn toml_remove_server(doc: &mut DocumentMut) {
    if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_mut) {
        servers.remove(SERVER_KEY);
    }
}

// ---- shared safe-write primitives ------------------------------------------

fn unreadable(path: &Path, detail: &str) -> String {
    format!(
        "{} couldn't be read, so it was left untouched: {detail}",
        path.display()
    )
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut sidecar: OsString = path.as_os_str().to_os_string();
    sidecar.push(suffix);
    PathBuf::from(sidecar)
}

fn bytes_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn read_bounded_leaf(file: &mut File, path: &Path) -> Result<Vec<u8>, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_SETTINGS_FILE_BYTES {
        return Err(format!(
            "{} is larger than Code Hangar's 8 MiB settings safety limit; nothing was changed",
            path.display()
        ));
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ObjectIdentity {
    volume: u64,
    file: u64,
}

#[derive(Debug)]
struct AtomicWriteError {
    message: String,
    recovery_preserved: bool,
}

impl AtomicWriteError {
    fn recovery_preserved(message: String) -> Self {
        Self {
            message,
            recovery_preserved: true,
        }
    }
}

impl From<String> for AtomicWriteError {
    fn from(message: String) -> Self {
        Self {
            message,
            recovery_preserved: false,
        }
    }
}

impl From<AtomicWriteError> for String {
    fn from(error: AtomicWriteError) -> Self {
        error.message
    }
}

struct PinnedDirectory {
    path: PathBuf,
    identity: ObjectIdentity,
    handle: File,
}

impl PinnedDirectory {
    fn open(path: &Path, destination: bool) -> Result<Self, String> {
        require_plain_path_entry(path, true)?;
        let handle = open_directory_handle(path, destination)
            .map_err(|error| format!("Code Hangar couldn't pin {}: {error}", path.display()))?;
        let (identity, is_directory, is_reparse, _) =
            handle_characteristics(&handle).map_err(|error| error.to_string())?;
        if !is_directory || is_reparse {
            return Err(link_refusal(path));
        }
        let pinned = Self {
            path: path.to_path_buf(),
            identity,
            handle,
        };
        pinned.verify()?;
        Ok(pinned)
    }

    fn verify(&self) -> Result<(), String> {
        require_plain_path_entry(&self.path, true)?;
        let (identity, is_directory, is_reparse, _) =
            handle_characteristics(&self.handle).map_err(|error| error.to_string())?;
        if identity != self.identity || !is_directory || is_reparse {
            return Err(format!(
                "{} changed while Code Hangar was using the settings folder; nothing else was changed",
                self.path.display()
            ));
        }
        #[cfg(not(windows))]
        {
            let reopened =
                open_directory_handle(&self.path, false).map_err(|error| error.to_string())?;
            if handle_characteristics(&reopened)
                .map(|value| value.0)
                .map_err(|error| error.to_string())?
                != self.identity
            {
                return Err("the settings folder identity changed".to_string());
            }
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::{
                GetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_HANDLE,
            };
            use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;
            if unsafe { FlushFileBuffers(self.handle.as_raw_handle() as _) } != 0 {
                return Ok(());
            }
            let code = unsafe { GetLastError() };
            if code == ERROR_ACCESS_DENIED || code == ERROR_INVALID_HANDLE {
                return Ok(());
            }
            Err(io::Error::from_raw_os_error(code as i32).to_string())
        }
        #[cfg(not(windows))]
        {
            self.handle.sync_all().map_err(|error| error.to_string())
        }
    }
}

struct SecureConfigFiles {
    path: PathBuf,
    directories: Vec<PinnedDirectory>,
}

impl SecureConfigFiles {
    fn open(
        host: Host,
        home: &Path,
        create_host_directories: bool,
    ) -> Result<Option<Self>, String> {
        validate_settings_home(home)?;
        let mut directories = Vec::new();
        let mut home_chain: Vec<_> = home
            .ancestors()
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        home_chain.reverse();
        let config_path = host_config_path(host, home);
        let destination = config_path
            .parent()
            .ok_or_else(|| "The AI app settings path has no parent folder".to_string())?;
        for path in home_chain {
            directories.push(PinnedDirectory::open(path, path == destination)?);
        }

        let segments = host.relative_segments();
        let mut parent = home.to_path_buf();
        for segment in &segments[..segments.len().saturating_sub(1)] {
            parent.push(segment);
            match fs::symlink_metadata(&parent) {
                Ok(_) => {}
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound && create_host_directories =>
                {
                    directories
                        .last()
                        .ok_or_else(|| "The settings home could not be pinned".to_string())?
                        .verify()?;
                    match fs::create_dir(&parent) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error.to_string()),
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.to_string()),
            }
            directories.push(PinnedDirectory::open(&parent, parent == destination)?);
        }
        for directory in &directories {
            directory.verify()?;
        }
        Ok(Some(Self {
            path: host_config_path(host, home),
            directories,
        }))
    }

    fn parent(&self) -> Result<&PinnedDirectory, String> {
        self.directories
            .last()
            .ok_or_else(|| "The settings folder was not pinned".to_string())
    }

    fn verify(&self) -> Result<(), String> {
        for directory in &self.directories {
            directory.verify()?;
        }
        Ok(())
    }

    fn leaf_path(&self, suffix: &str) -> PathBuf {
        sidecar_path(&self.path, suffix)
    }

    fn leaf_name(&self, suffix: &str) -> Result<OsString, String> {
        self.leaf_path(suffix)
            .file_name()
            .map(|name| name.to_os_string())
            .ok_or_else(|| "The settings file has no local filename".to_string())
    }

    fn leaf_exists(&self, suffix: &str) -> bool {
        fs::symlink_metadata(self.leaf_path(suffix)).is_ok()
    }

    fn read_leaf(&self, suffix: &str, mutation: bool) -> Result<Option<LockedLeaf>, String> {
        self.verify()?;
        let path = self.leaf_path(suffix);
        match fs::symlink_metadata(&path) {
            Ok(_) => require_plain_path_entry(&path, false)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        }
        let mut file = open_file_handle(&path, mutation)
            .map_err(|error| format!("Code Hangar couldn't pin {}: {error}", path.display()))?;
        let (identity, is_directory, is_reparse, links) =
            handle_characteristics(&file).map_err(|error| error.to_string())?;
        if is_directory || is_reparse || links != 1 {
            return Err(link_refusal(&path));
        }
        let bytes = read_bounded_leaf(&mut file, &path)?;
        let locked = LockedLeaf {
            path,
            identity,
            file,
            bytes,
            mutation,
        };
        locked.verify(self)?;
        Ok(Some(locked))
    }

    fn replace_private_leaf(&self, suffix: &str, contents: &[u8]) -> Result<(), String> {
        let current = self.read_leaf(suffix, true)?;
        self.atomic_write_leaf(suffix, contents, current)
            .map_err(String::from)
    }

    fn atomic_write_leaf(
        &self,
        suffix: &str,
        contents: &[u8],
        current: Option<LockedLeaf>,
    ) -> Result<(), AtomicWriteError> {
        if contents.len() as u64 > MAX_SETTINGS_FILE_BYTES {
            return Err(format!(
                "{} would be larger than Code Hangar's 8 MiB settings safety limit; nothing was changed",
                self.leaf_path(suffix).display()
            )
            .into());
        }
        self.verify()?;
        if let Some(locked) = current.as_ref() {
            if locked.path != self.leaf_path(suffix) {
                return Err("The locked settings file did not match the write target"
                    .to_string()
                    .into());
            }
            locked.verify(self)?;
        } else if self.leaf_exists(suffix) {
            return Err(format!(
                "{} appeared while Code Hangar was preparing the settings update; nothing was replaced",
                self.leaf_path(suffix).display()
            )
            .into());
        }

        let temp_suffix = format!("{suffix}{TEMP_SUFFIX}");
        // Host configs contain the connector token and private DB path. Never
        // inherit an existing broad ACL into a new object.
        let mut temp = TempLeaf::create(self, &temp_suffix)?;
        temp.file
            .write_all(contents)
            .and_then(|_| temp.file.sync_all())
            .map_err(|error| error.to_string())?;
        let verified = read_bounded_leaf(&mut temp.file, &temp.path)?;
        if verified != contents {
            return Err("Code Hangar couldn't verify its temporary settings file"
                .to_string()
                .into());
        }
        temp.verify(self)?;
        self.verify()?;
        if let Some(locked) = current.as_ref() {
            locked.verify(self)?;
        }
        let destination = self.parent()?;
        let destination_name = self.leaf_name(suffix)?;
        if let Some(locked) = current {
            if let Err(error) = locked.remove_exact_for_promotion(self) {
                if error.removed {
                    temp.cleanup_on_drop = false;
                    return Err(AtomicWriteError::recovery_preserved(error.message));
                }
                return Err(error.message.into());
            }
            run_after_target_delete_hook(&self.leaf_path(suffix));
        }
        if let Err(error) = rename_open_file(&temp.file, &temp.path, destination, &destination_name)
        {
            // The temporary file is complete and verified. Retain it for
            // recovery, especially when a concurrent writer claimed the old
            // name: no replacement or cleanup may touch that new object.
            temp.cleanup_on_drop = false;
            return Err(AtomicWriteError::recovery_preserved(format!(
                "Code Hangar couldn't atomically save {}: {error}",
                self.leaf_path(suffix).display()
            )));
        }
        temp.path = self.leaf_path(suffix);
        temp.cleanup_on_drop = false;
        destination.sync().map_err(|error| {
            AtomicWriteError::recovery_preserved(format!(
                "Code Hangar saved the settings but couldn't sync their folder: {error}"
            ))
        })?;
        temp.verify(self)
            .map_err(AtomicWriteError::recovery_preserved)?;
        let saved = read_bounded_leaf(&mut temp.file, &temp.path)
            .map_err(AtomicWriteError::recovery_preserved)?;
        if saved != contents {
            return Err(AtomicWriteError::recovery_preserved(
                "Code Hangar couldn't verify the saved settings file".to_string(),
            ));
        }
        Ok(())
    }

    fn remove_leaf(&self, suffix: &str) -> Result<(), String> {
        let Some(leaf) = self.read_leaf(suffix, true)? else {
            return Ok(());
        };
        leaf.remove_exact(self)
    }
}

fn validate_settings_home(home: &Path) -> Result<(), String> {
    if !home.is_absolute()
        || home
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("The AI app settings home must be an absolute local path".to_string());
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_REMOTE: u32 = 4;
        let drive = match home.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
                _ => {
                    return Err(
                        "The AI app settings home must be an absolute local path".to_string()
                    )
                }
            },
            _ => return Err("The AI app settings home must be an absolute local path".to_string()),
        };
        let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
        if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
            return Err("The AI app settings home must be an absolute local path".to_string());
        }
    }
    Ok(())
}

struct LockedLeaf {
    path: PathBuf,
    identity: ObjectIdentity,
    file: File,
    bytes: Vec<u8>,
    mutation: bool,
}

struct ExactRemoveError {
    message: String,
    removed: bool,
}

impl LockedLeaf {
    fn verify(&self, files: &SecureConfigFiles) -> Result<(), String> {
        files.verify()?;
        require_plain_path_entry(&self.path, false)?;
        let (identity, is_directory, is_reparse, links) =
            handle_characteristics(&self.file).map_err(|error| error.to_string())?;
        if identity != self.identity || is_directory || is_reparse || links != 1 {
            return Err(format!(
                "{} changed while Code Hangar was using it; nothing else was changed",
                self.path.display()
            ));
        }
        #[cfg(not(windows))]
        {
            let reopened =
                open_file_handle(&self.path, false).map_err(|error| error.to_string())?;
            if handle_characteristics(&reopened)
                .map(|value| value.0)
                .map_err(|error| error.to_string())?
                != self.identity
            {
                return Err("the settings file identity changed".to_string());
            }
        }
        Ok(())
    }

    fn remove_exact(self, files: &SecureConfigFiles) -> Result<(), String> {
        self.remove_exact_for_promotion(files)
            .map_err(|error| error.message)
    }

    fn harden_private(mut self, files: &SecureConfigFiles) -> Result<(), String> {
        self.verify(files)?;
        let dacl_handle = open_file_dacl_handle(&self.path).map_err(|error| {
            format!(
                "Code Hangar couldn't protect {}: {error}",
                self.path.display()
            )
        })?;
        let (identity, is_directory, is_reparse, links) =
            handle_characteristics(&dacl_handle).map_err(|error| error.to_string())?;
        if identity != self.identity || is_directory || is_reparse || links != 1 {
            return Err(format!(
                "{} changed while Code Hangar was protecting it; nothing else was changed",
                self.path.display()
            ));
        }
        hangar_fs::apply_current_user_private_dacl(&dacl_handle, false).map_err(|error| {
            format!(
                "Code Hangar couldn't make {} private: {error}",
                self.path.display()
            )
        })?;
        if !hangar_fs::windows_dacl_is_current_user_private(&dacl_handle, false)
            .map_err(|error| error.to_string())?
        {
            return Err(format!(
                "Code Hangar couldn't verify the private permissions on {}",
                self.path.display()
            ));
        }
        self.verify(files)?;
        let after = read_bounded_leaf(&mut self.file, &self.path)?;
        if after != self.bytes {
            return Err(format!(
                "{} changed while Code Hangar was protecting it",
                self.path.display()
            ));
        }
        Ok(())
    }

    fn remove_exact_for_promotion(
        mut self,
        files: &SecureConfigFiles,
    ) -> Result<(), ExactRemoveError> {
        self.verify(files).map_err(|message| ExactRemoveError {
            message,
            removed: false,
        })?;
        if !self.mutation {
            return Err(ExactRemoveError {
                message: "The settings file was not opened for removal".to_string(),
                removed: false,
            });
        }
        // The identity pin prevents path/object swaps. Re-read the held object
        // immediately before deletion as a separate content pin: a host that
        // edited its settings in place after our snapshot must keep those newer
        // bytes, and the prepared replacement must not be promoted over them.
        run_before_target_content_recheck_hook(&self.path);
        let current =
            read_bounded_leaf(&mut self.file, &self.path).map_err(|message| ExactRemoveError {
                message,
                removed: false,
            })?;
        self.verify(files).map_err(|message| ExactRemoveError {
            message,
            removed: false,
        })?;
        if current != self.bytes {
            return Err(ExactRemoveError {
                message: format!(
                    "{} changed while Code Hangar was preparing the settings update; nothing was replaced",
                    self.path.display()
                ),
                removed: false,
            });
        }
        let parent = files.parent().map_err(|message| ExactRemoveError {
            message,
            removed: false,
        })?;
        delete_open_file(&self.file, &self.path).map_err(|error| ExactRemoveError {
            message: error.to_string(),
            removed: false,
        })?;
        drop(self.file);
        parent.sync().map_err(|message| ExactRemoveError {
            message,
            removed: true,
        })
    }
}

struct TempLeaf {
    path: PathBuf,
    identity: ObjectIdentity,
    file: File,
    cleanup_on_drop: bool,
}

impl TempLeaf {
    fn create(files: &SecureConfigFiles, suffix: &str) -> Result<Self, String> {
        files.verify()?;
        let path = files.leaf_path(suffix);
        if fs::symlink_metadata(&path).is_ok() {
            require_plain_path_entry(&path, false)?;
            return Err(format!(
                "Code Hangar found an unexpected temporary settings file at {}",
                path.display()
            ));
        }
        let file = create_new_file_handle(&path).map_err(|error| error.to_string())?;
        let (identity, is_directory, is_reparse, links) =
            handle_characteristics(&file).map_err(|error| error.to_string())?;
        if is_directory || is_reparse || links != 1 {
            return Err(link_refusal(&path));
        }
        let secured = hangar_fs::apply_current_user_private_dacl(&file, false);
        if let Err(error) = secured {
            let cleanup = delete_open_file(&file, &path);
            return Err(match cleanup {
                Ok(()) => format!("Code Hangar couldn't protect its temporary settings file: {error}"),
                Err(cleanup) => format!(
                    "Code Hangar couldn't protect its temporary settings file: {error}. Its empty exact object also could not be removed: {cleanup}"
                ),
            });
        }
        Ok(Self {
            path,
            identity,
            file,
            cleanup_on_drop: true,
        })
    }

    fn verify(&self, files: &SecureConfigFiles) -> Result<(), String> {
        files.verify()?;
        require_plain_path_entry(&self.path, false)?;
        let (identity, is_directory, is_reparse, links) =
            handle_characteristics(&self.file).map_err(|error| error.to_string())?;
        if identity != self.identity || is_directory || is_reparse || links != 1 {
            return Err("The temporary settings file identity changed".to_string());
        }
        Ok(())
    }
}

impl Drop for TempLeaf {
    fn drop(&mut self) {
        if self.cleanup_on_drop {
            let _ = delete_open_file(&self.file, &self.path);
        }
    }
}

#[cfg(test)]
type AfterTargetDeleteHook = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
type BeforeTargetContentRecheckHook = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    static AFTER_TARGET_DELETE_HOOK: std::cell::RefCell<Option<AfterTargetDeleteHook>> =
        std::cell::RefCell::new(None);
    static BEFORE_TARGET_CONTENT_RECHECK_HOOK: std::cell::RefCell<Option<BeforeTargetContentRecheckHook>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
fn set_before_target_content_recheck_hook(hook: impl FnOnce(&Path) + 'static) {
    BEFORE_TARGET_CONTENT_RECHECK_HOOK.with(|slot| {
        let previous = slot.borrow_mut().replace(Box::new(hook));
        assert!(
            previous.is_none(),
            "a target-content-recheck test hook was already installed"
        );
    });
}

#[cfg(test)]
fn run_before_target_content_recheck_hook(path: &Path) {
    BEFORE_TARGET_CONTENT_RECHECK_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(not(test))]
fn run_before_target_content_recheck_hook(_path: &Path) {}

#[cfg(test)]
fn set_after_target_delete_hook(hook: impl FnOnce(&Path) + 'static) {
    AFTER_TARGET_DELETE_HOOK.with(|slot| {
        let previous = slot.borrow_mut().replace(Box::new(hook));
        assert!(
            previous.is_none(),
            "an atomic-write test hook was already installed"
        );
    });
}

#[cfg(test)]
fn run_after_target_delete_hook(path: &Path) {
    AFTER_TARGET_DELETE_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(not(test))]
fn run_after_target_delete_hook(_path: &Path) {}

fn read_registration_state(files: &SecureConfigFiles) -> Result<Option<RegistrationState>, String> {
    let Some(state_file) = files.read_leaf(STATE_SUFFIX, false)? else {
        return Ok(None);
    };
    let state: RegistrationState = serde_json::from_slice(&state_file.bytes).map_err(|error| {
        format!(
            "Code Hangar couldn't read its connection record at {}: {error}",
            state_file.path.display()
        )
    })?;
    Ok(Some(state))
}

fn write_registration_state(
    files: &SecureConfigFiles,
    state: &RegistrationState,
) -> Result<(), String> {
    let text = serde_json::to_string(state).map_err(|error| error.to_string())?;
    files.replace_private_leaf(STATE_SUFFIX, text.as_bytes())
}

fn remove_registration_state(files: &SecureConfigFiles) -> Result<(), String> {
    files.remove_leaf(STATE_SUFFIX)
}

fn remove_registration_artifacts(files: &SecureConfigFiles) -> Result<(), String> {
    // Once a parseable config no longer contains our entry, neither the full
    // pre-image nor the hash-only state can repair anything. Remove each exact
    // held object instead of retaining a hidden copy of unrelated provider
    // settings indefinitely.
    files.remove_leaf(BACKUP_SUFFIX)?;
    remove_registration_state(files)
}

fn backup_bytes(files: &SecureConfigFiles, original: &[u8]) -> Result<(), String> {
    files.replace_private_leaf(BACKUP_SUFFIX, original)?;
    let reread = files
        .read_leaf(BACKUP_SUFFIX, false)?
        .ok_or_else(|| "The settings backup disappeared".to_string())?;
    if reread.bytes != original {
        return Err(format!(
            "Code Hangar couldn't check the backup it saved to {}",
            reread.path.display()
        ));
    }
    Ok(())
}

fn registration_baseline(
    files: &SecureConfigFiles,
    current: Option<&LockedLeaf>,
    already_registered: bool,
    sanitized_bytes: &[u8],
) -> Result<(bool, Option<String>), String> {
    let current_bytes = current.map(|file| file.bytes.as_slice());
    if already_registered {
        if let Some(state) = read_registration_state(files)? {
            let registered_bytes_are_unchanged = current_bytes
                .map(bytes_hash)
                .is_some_and(|hash| hash == state.registered_hash);
            if state.schema_version == STATE_SCHEMA_VERSION && registered_bytes_are_unchanged {
                if !state.original_exists && state.original_hash.is_none() {
                    return Ok((false, None));
                }
                if let Some(expected_hash) = state.original_hash.as_deref() {
                    if let Some(backup) = files.read_leaf(BACKUP_SUFFIX, false)? {
                        if bytes_hash(&backup.bytes) == expected_hash {
                            return Ok((true, Some(expected_hash.to_string())));
                        }
                    }
                }
            }
        }

        // A legacy registration, or a host-edited config, needs a fresh token-free
        // baseline. Reusing the older backup here would discard the host's changes
        // after a token rotation followed by Disconnect.
        let _source = current.ok_or_else(|| {
            "Code Hangar could not preserve the original settings for its backup".to_string()
        })?;
        backup_bytes(files, sanitized_bytes)?;
        return Ok((true, Some(bytes_hash(sanitized_bytes))));
    }

    if let Some(current) = current {
        backup_bytes(files, &current.bytes)?;
        let current_bytes = current.bytes.as_slice();
        Ok((true, Some(bytes_hash(current_bytes))))
    } else {
        Ok((false, None))
    }
}

enum RestoreResult {
    Restored,
    NotRestored(LockedLeaf),
}

fn restore_original_if_unchanged(
    files: &SecureConfigFiles,
    state: &RegistrationState,
    current: LockedLeaf,
) -> Result<RestoreResult, String> {
    if state.schema_version != STATE_SCHEMA_VERSION {
        return Ok(RestoreResult::NotRestored(current));
    }
    if bytes_hash(&current.bytes) != state.registered_hash {
        return Ok(RestoreResult::NotRestored(current));
    }

    if state.original_exists {
        let Some(expected_hash) = state.original_hash.as_deref() else {
            return Ok(RestoreResult::NotRestored(current));
        };
        let Some(original) = files.read_leaf(BACKUP_SUFFIX, false)? else {
            return Ok(RestoreResult::NotRestored(current));
        };
        if bytes_hash(&original.bytes) != expected_hash {
            return Ok(RestoreResult::NotRestored(current));
        }
        files.atomic_write_leaf("", &original.bytes, Some(current))?;
    } else {
        current.remove_exact(files)?;
    }
    Ok(RestoreResult::Restored)
}

fn restore_original_if_unchanged_fresh(
    files: &SecureConfigFiles,
    state: &RegistrationState,
) -> Result<bool, String> {
    let Some(current) = files.read_leaf("", true)? else {
        return Ok(false);
    };
    Ok(matches!(
        restore_original_if_unchanged(files, state, current)?,
        RestoreResult::Restored
    ))
}

fn link_refusal(path: &Path) -> String {
    format!(
        "Code Hangar won't change a settings file through a link, junction, directory or additional hard-link at {}",
        path.display()
    )
}

fn require_plain_path_entry(path: &Path, directory: bool) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    #[allow(unused_mut)]
    let mut is_reparse = metadata.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
        const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
        const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
        is_reparse = is_reparse
            || metadata.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
                != 0;
    }
    if is_reparse || (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(link_refusal(path));
    }
    Ok(())
}

#[cfg(windows)]
fn open_directory_handle(path: &Path, destination: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_ADD_FILE: u32 = 0x0000_0002;
    const FILE_TRAVERSE: u32 = 0x0000_0020;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = fs::OpenOptions::new();
    let mut access = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    if destination {
        access |= FILE_ADD_FILE;
    }
    options
        .access_mode(access)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        );
    options.open(path)
}

#[cfg(not(windows))]
fn open_directory_handle(path: &Path, _destination: bool) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn open_file_handle(path: &Path, mutation: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = fs::OpenOptions::new();
    let mut access = GENERIC_READ | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    if mutation {
        access |= DELETE;
    }
    // Windows validates sharing in both directions. Because this handle grants
    // only FILE_SHARE_READ, it cannot coexist with any ordinary handle that
    // already has write/delete access, and no new writer/deleter can open while
    // this pin lives. The content re-read before promotion is an additional
    // fail-closed check, not the sole exclusion mechanism.
    options
        .access_mode(access)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    options.open(path)
}

#[cfg(windows)]
fn open_file_dacl_handle(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = fs::OpenOptions::new();
    options
        .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    options.open(path)
}

#[cfg(not(windows))]
fn open_file_handle(path: &Path, _mutation: bool) -> io::Result<File> {
    File::open(path)
}

#[cfg(not(windows))]
fn open_file_dacl_handle(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn create_new_file_handle(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(
            GENERIC_READ
                | GENERIC_WRITE
                | DELETE
                | READ_CONTROL
                | WRITE_DAC
                | FILE_READ_ATTRIBUTES
                | SYNCHRONIZE,
        )
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    options.open(path)
}

#[cfg(not(windows))]
fn create_new_file_handle(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

#[cfg(windows)]
fn handle_characteristics(file: &File) -> io::Result<(ObjectIdentity, bool, bool, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let attributes = info.dwFileAttributes;
    let file_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    Ok((
        ObjectIdentity {
            volume: info.dwVolumeSerialNumber as u64,
            file: file_id,
        },
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        attributes
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0,
        info.nNumberOfLinks,
    ))
}

#[cfg(unix)]
fn handle_characteristics(file: &File) -> io::Result<(ObjectIdentity, bool, bool, u32)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((
        ObjectIdentity {
            volume: metadata.dev(),
            file: metadata.ino(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        metadata.nlink().try_into().unwrap_or(u32::MAX),
    ))
}

#[cfg(not(any(windows, unix)))]
fn handle_characteristics(file: &File) -> io::Result<(ObjectIdentity, bool, bool, u32)> {
    let metadata = file.metadata()?;
    Ok((
        ObjectIdentity {
            volume: 0,
            file: metadata.len(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        1,
    ))
}

#[cfg(windows)]
fn rename_open_file(
    file: &File,
    _source: &Path,
    destination: &PinnedDirectory,
    destination_name: &std::ffi::OsStr,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;
    const FILE_RENAME_INFORMATION: i32 = 10;
    #[repr(C)]
    struct IoStatusBlock {
        status: isize,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *const core::ffi::c_void,
            length: u32,
            file_information_class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }
    let name: Vec<u16> = destination_name.encode_wide().collect();
    if name.is_empty() || name.iter().any(|unit| matches!(*unit, 0 | 47 | 58 | 92)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid settings filename",
        ));
    }
    let header = std::mem::size_of::<FILE_RENAME_INFO>();
    let name_bytes = name.len() * 2;
    let total = header + name_bytes;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = destination.handle.as_raw_handle() as _;
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    let mut status_block = IoStatusBlock {
        status: 0,
        information: 0,
    };
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            total as u32,
            FILE_RENAME_INFORMATION,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        let error = io::Error::from_raw_os_error(code as i32);
        return Err(match error.raw_os_error() {
            Some(80 | 183) => io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the settings filename was occupied by another process",
            ),
            _ => error,
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_open_file(
    _file: &File,
    source: &Path,
    destination: &PinnedDirectory,
    destination_name: &std::ffi::OsStr,
) -> io::Result<()> {
    let target = destination.path.join(destination_name);
    // `rename` replaces on POSIX. Link-then-unlink gives the same-directory
    // promotion a kernel-enforced no-replace create at the destination name.
    fs::hard_link(source, target)?;
    fs::remove_file(source)
}

#[cfg(windows)]
fn delete_open_file(file: &File, _path: &Path) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            std::ptr::addr_of!(disposition).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn delete_open_file(_file: &File, path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[cfg(windows)]
    fn make_test_junction(target: &Path, link: &Path) {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return;
        }
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("cmd.exe should be available for the junction regression tests");
        assert!(
            output.status.success(),
            "mklink /J failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    fn remove_test_junction(link: &Path) {
        fs::remove_dir(link).expect("the test junction should be removable as an entry");
    }

    fn spec() -> ServerSpec {
        ServerSpec {
            command: r"C:\Apps\code-hangar-mcp.exe".to_string(),
            args: vec![],
            env: vec![
                ("CODEHANGAR_MCP_TOKEN".to_string(), "tok-123".to_string()),
                (
                    "CODEHANGAR_DB_PATH".to_string(),
                    r"C:\Roaming\local.codehangar.desktop\codehangar.sqlite3".to_string(),
                ),
            ],
            startup_timeout_sec: 20,
        }
    }

    #[test]
    fn registers_into_absent_json_then_reports_registered() {
        let home = tempdir().unwrap();
        let host = Host::Cursor;
        assert!(!status(host, home.path()).registered);
        register(host, home.path(), &spec()).unwrap();

        let st = status(host, home.path());
        assert!(st.config_exists && st.readable && st.registered);

        let value = read_json(&host_config_path(host, home.path())).unwrap();
        let entry = &value["mcpServers"]["code-hangar"];
        assert_eq!(entry["command"], r"C:\Apps\code-hangar-mcp.exe");
        assert_eq!(entry["env"]["CODEHANGAR_MCP_TOKEN"], "tok-123");
        #[cfg(windows)]
        {
            let config = File::open(host_config_path(host, home.path())).unwrap();
            assert!(hangar_fs::windows_dacl_is_current_user_private(&config, false).unwrap());
        }
    }

    #[test]
    fn oversized_settings_are_refused_before_parse_or_sidecar_creation() {
        let home = tempdir().unwrap();
        let host = Host::Cursor;
        let path = host_config_path(host, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = File::create(&path).unwrap();
        file.set_len(MAX_SETTINGS_FILE_BYTES + 1).unwrap();
        drop(file);

        let error = register(host, home.path(), &spec()).unwrap_err();
        assert!(error.contains("8 MiB settings safety limit"), "{error}");
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            MAX_SETTINGS_FILE_BYTES + 1
        );
        for suffix in [BACKUP_SUFFIX, STATE_SUFFIX, TEMP_SUFFIX] {
            assert!(
                !sidecar_path(&path, suffix).exists(),
                "an oversized input must not create {suffix}"
            );
        }
    }

    #[test]
    fn in_place_change_before_promotion_is_refused_without_deleting_new_bytes() {
        let home = tempdir().unwrap();
        let host = Host::Cursor;
        let path = host_config_path(host, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = br#"{"mcpServers":{},"owner":"original"}"#;
        let replacement = br#"{"mcpServers":{},"owner":"concurrent"}"#;
        fs::write(&path, original).unwrap();

        let files = SecureConfigFiles::open(host, home.path(), false)
            .unwrap()
            .unwrap();
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let (identity, is_directory, is_reparse, links) = handle_characteristics(&file).unwrap();
        assert!(!is_directory && !is_reparse && links == 1);
        let bytes = read_bounded_leaf(&mut file, &path).unwrap();
        let mut writer = file.try_clone().unwrap();
        let expected_path = path.clone();
        set_before_target_content_recheck_hook(move |target| {
            assert_eq!(target, expected_path);
            writer.seek(SeekFrom::Start(0)).unwrap();
            writer.set_len(0).unwrap();
            writer.write_all(replacement).unwrap();
            writer.sync_all().unwrap();
        });
        let locked = LockedLeaf {
            path: path.clone(),
            identity,
            file,
            bytes,
            mutation: true,
        };

        let error = locked.remove_exact_for_promotion(&files).unwrap_err();
        assert!(!error.removed);
        assert!(error
            .message
            .contains("changed while Code Hangar was preparing"));
        assert_eq!(fs::read(&path).unwrap(), replacement);
    }

    #[cfg(windows)]
    #[test]
    fn preexisting_writer_cannot_coexist_with_the_mutation_pin() {
        use std::os::windows::fs::OpenOptionsExt;

        const GENERIC_WRITE: u32 = 0x4000_0000;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        const ERROR_SHARING_VIOLATION: i32 = 32;

        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"mcpServers":{}}"#).unwrap();

        // This writer deliberately allows a later reader and deleter. Windows
        // still rejects our mutation pin because that pin's reciprocal share
        // mode does not allow the already-granted WRITE access.
        let writer = fs::OpenOptions::new()
            .access_mode(GENERIC_WRITE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        let error = open_file_handle(&path, true).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION));

        drop(writer);
        open_file_handle(&path, true).expect("the mutation pin opens after the writer closes");
    }

    #[test]
    fn startup_hardening_preserves_sensitive_config_and_sidecar_bytes() {
        let home = tempdir().unwrap();
        let host = Host::Cursor;
        let path = host_config_path(host, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let config = br#"{"mcpServers":{"code-hangar":{"command":"C:\\Apps\\code-hangar-mcp.exe","env":{"CODEHANGAR_MCP_TOKEN":"private-token"}}}}"#;
        fs::write(&path, config).unwrap();
        let temp_path = sidecar_path(&path, TEMP_SUFFIX);
        let temp = b"recovery bytes with CODEHANGAR_MCP_TOKEN=private-token";
        fs::write(&temp_path, temp).unwrap();

        assert!(harden_existing_sensitive_files(host, home.path()).unwrap());
        assert_eq!(fs::read(&path).unwrap(), config);
        assert_eq!(fs::read(&temp_path).unwrap(), temp);
        #[cfg(windows)]
        {
            let config_handle = File::open(&path).unwrap();
            let temp_handle = File::open(&temp_path).unwrap();
            assert!(
                hangar_fs::windows_dacl_is_current_user_private(&config_handle, false).unwrap()
            );
            assert!(hangar_fs::windows_dacl_is_current_user_private(&temp_handle, false).unwrap());
        }
    }

    #[test]
    fn startup_hardening_does_not_rewrite_unrelated_host_config() {
        let home = tempdir().unwrap();
        let host = Host::Cursor;
        let path = host_config_path(host, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let unrelated = br#"{"mcpServers":{"other":{"command":"other.exe"}},"theme":"dark"}"#;
        fs::write(&path, unrelated).unwrap();

        assert!(!harden_existing_sensitive_files(host, home.path()).unwrap());
        assert_eq!(fs::read(&path).unwrap(), unrelated);
    }

    #[test]
    fn register_preserves_other_servers_and_keys_and_backs_up() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Claude, home.path());
        fs::write(
            &path,
            r#"{"numStartups":7,"mcpServers":{"existing":{"command":"other"}}}"#,
        )
        .unwrap();

        register(Host::Claude, home.path(), &spec()).unwrap();

        let value = read_json(&path).unwrap();
        // Our entry was added; the other server and unrelated key survive.
        assert!(value["mcpServers"]["code-hangar"].is_object());
        assert_eq!(value["mcpServers"]["existing"]["command"], "other");
        assert_eq!(value["numStartups"], 7);
        // A verified backup of the original was written.
        let mut bak: OsString = path.as_os_str().to_os_string();
        bak.push(BACKUP_SUFFIX);
        let backup_path = PathBuf::from(bak);
        assert!(backup_path.exists());
        #[cfg(windows)]
        {
            // Registration must tighten even an existing inherited host config;
            // the plaintext token and the full pre-image may never retain a
            // broad inherited DACL.
            let config = File::open(&path).unwrap();
            let backup = File::open(&backup_path).unwrap();
            assert!(hangar_fs::windows_dacl_is_current_user_private(&config, false).unwrap());
            assert!(hangar_fs::windows_dacl_is_current_user_private(&backup, false).unwrap());
        }
    }

    #[test]
    fn refuses_to_touch_unparseable_json() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ this is : not json ").unwrap();

        let error = register(Host::Cursor, home.path(), &spec()).unwrap_err();
        assert!(error.contains("left untouched"));
        // The malformed file is unchanged.
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ this is : not json ");
        assert!(!status(Host::Cursor, home.path()).readable);
    }

    #[test]
    fn json_round_trip_register_then_unregister_restores_other_content() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Claude, home.path());
        fs::write(&path, r#"{"mcpServers":{"existing":{"command":"other"}}}"#).unwrap();

        register(Host::Claude, home.path(), &spec()).unwrap();
        assert!(unregister(Host::Claude, home.path()).unwrap());

        let value = read_json(&path).unwrap();
        assert!(value["mcpServers"].get("code-hangar").is_none());
        assert_eq!(value["mcpServers"]["existing"]["command"], "other");
        // A second unregister is a no-op.
        assert!(!unregister(Host::Claude, home.path()).unwrap());
    }

    #[test]
    fn json_round_trip_restores_exact_bytes_without_persisting_the_token() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = b"{\n  \"mcpServers\": {}\n}";
        fs::write(&path, original).unwrap();

        register(Host::Cursor, home.path(), &spec()).unwrap();

        let state_path = sidecar_path(&path, STATE_SUFFIX);
        let state_text = fs::read_to_string(&state_path).unwrap();
        assert!(!state_text.contains("tok-123"));
        assert!(!state_text.contains("code-hangar-mcp"));
        let backup_path = sidecar_path(&path, BACKUP_SUFFIX);
        assert_eq!(fs::read(&backup_path).unwrap(), original);

        assert!(unregister(Host::Cursor, home.path()).unwrap());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!backup_path.exists());
        assert!(!state_path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn config_backup_and_state_are_private_before_token_bytes_are_published() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = b"{\n  \"mcpServers\": {},\n  \"thirdPartyKey\": \"keep-private\"\n}\n";
        fs::write(&path, original).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        let mut source_options = fs::OpenOptions::new();
        source_options
            .access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC)
            .share_mode(0);
        let source = source_options.open(&path).unwrap();
        hangar_fs::apply_current_user_private_dacl(&source, false).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(&source, false).unwrap());
        drop(source);

        register(Host::Cursor, home.path(), &spec()).unwrap();

        let config = fs::File::open(&path).unwrap();
        let backup_path = sidecar_path(&path, BACKUP_SUFFIX);
        let backup = fs::File::open(&backup_path).unwrap();
        let state_path = sidecar_path(&path, STATE_SUFFIX);
        let state = fs::File::open(&state_path).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(&config, false).unwrap());
        assert!(hangar_fs::windows_dacl_is_current_user_private(&backup, false).unwrap());
        assert!(hangar_fs::windows_dacl_is_current_user_private(&state, false).unwrap());
        assert_eq!(fs::read(&backup_path).unwrap(), original);
        assert!(fs::read_to_string(&path).unwrap().contains("tok-123"));
        drop((config, backup, state));

        assert!(unregister(Host::Cursor, home.path()).unwrap());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!backup_path.exists());
        assert!(!state_path.exists());
    }

    #[test]
    fn absent_config_is_removed_again_after_an_unchanged_round_trip() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());

        register(Host::Cursor, home.path(), &spec()).unwrap();
        assert!(path.exists());
        assert!(unregister(Host::Cursor, home.path()).unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn unregister_cleans_sidecars_when_the_host_already_removed_its_config() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"mcpServers":{},"keep":true}"#).unwrap();
        register(Host::Cursor, home.path(), &spec()).unwrap();
        let backup_path = sidecar_path(&path, BACKUP_SUFFIX);
        let state_path = sidecar_path(&path, STATE_SUFFIX);
        assert!(backup_path.exists());
        assert!(state_path.exists());

        fs::remove_file(&path).unwrap();
        assert!(!unregister(Host::Cursor, home.path()).unwrap());
        assert!(!backup_path.exists());
        assert!(!state_path.exists());
    }

    #[test]
    fn unregister_preserves_host_changes_made_while_connected() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Claude, home.path());
        let original = br#"{"mcpServers":{"existing":{"command":"other"}}}"#;
        fs::write(&path, original).unwrap();
        register(Host::Claude, home.path(), &spec()).unwrap();

        let mut changed = read_json(&path).unwrap();
        changed["theme"] = json!("dark");
        fs::write(&path, serde_json::to_string_pretty(&changed).unwrap()).unwrap();

        assert!(unregister(Host::Claude, home.path()).unwrap());
        let after = read_json(&path).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["mcpServers"]["existing"]["command"], "other");
        assert!(after["mcpServers"].get(SERVER_KEY).is_none());
        assert!(!sidecar_path(&path, BACKUP_SUFFIX).exists());
        assert!(!sidecar_path(&path, STATE_SUFFIX).exists());
    }

    #[test]
    fn reconnect_rotates_the_entry_without_overwriting_the_original_backup() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = br#"{"mcpServers":{},"keep":true}"#;
        fs::write(&path, original).unwrap();

        register(Host::Cursor, home.path(), &spec()).unwrap();
        let mut rotated = spec();
        rotated.env[0].1 = "tok-456".to_string();
        register(Host::Cursor, home.path(), &rotated).unwrap();

        assert_eq!(
            fs::read(sidecar_path(&path, BACKUP_SUFFIX)).unwrap(),
            original
        );
        assert!(unregister(Host::Cursor, home.path()).unwrap());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!sidecar_path(&path, BACKUP_SUFFIX).exists());
    }

    #[test]
    fn reconnect_keeps_host_changes_made_after_the_original_registration() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Cursor, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"mcpServers":{},"keep":true}"#).unwrap();

        register(Host::Cursor, home.path(), &spec()).unwrap();
        let mut changed = read_json(&path).unwrap();
        changed["theme"] = json!("dark");
        fs::write(&path, serde_json::to_string_pretty(&changed).unwrap()).unwrap();

        let mut rotated = spec();
        rotated.env[0].1 = "tok-456".to_string();
        register(Host::Cursor, home.path(), &rotated).unwrap();
        assert!(unregister(Host::Cursor, home.path()).unwrap());

        let after = read_json(&path).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["keep"], true);
        assert!(after["mcpServers"].get(SERVER_KEY).is_none());
        assert!(!sidecar_path(&path, BACKUP_SUFFIX).exists());
    }

    #[test]
    fn registers_into_codex_toml_and_preserves_comments() {
        let home = tempdir().unwrap();
        let path = host_config_path(Host::Codex, home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "# my codex config\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n",
        )
        .unwrap();

        register(Host::Codex, home.path(), &spec()).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my codex config"));
        assert!(text.contains("model = \"o3\""));
        assert!(text.contains("[mcp_servers.other]"));
        assert!(text.contains("[mcp_servers.code-hangar]"));
        assert!(text.contains("[mcp_servers.code-hangar.env]"));
        assert!(text.contains("startup_timeout_sec = 20"));

        let doc = read_toml(&path).unwrap();
        assert!(toml_registered(&doc));

        assert!(unregister(Host::Codex, home.path()).unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[mcp_servers.other]"));
        assert!(!text.contains("code-hangar"));
    }

    #[test]
    fn status_of_absent_config_is_readable_but_unregistered() {
        let home = tempdir().unwrap();
        let st = status(Host::Codex, home.path());
        assert_eq!(st.label, "ChatGPT");
        assert!(!st.config_exists);
        assert!(st.readable);
        assert!(!st.registered);
    }

    #[test]
    fn rejects_a_home_path_with_parent_traversal() {
        let root = tempdir().unwrap();
        let home = root.path().join("profile").join("..").join("other");
        let error = register(Host::Cursor, &home, &spec()).unwrap_err();
        assert!(error.contains("absolute local path"), "{error}");
        let inspected = status(Host::Cursor, &home);
        assert!(!inspected.config_exists && !inspected.readable && !inspected.registered);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_unc_homes_before_any_config_lookup() {
        let home = Path::new(r"\\server.invalid\profile\person");
        let error = register(Host::Cursor, home, &spec()).unwrap_err();
        assert!(error.contains("absolute local path"), "{error}");
        assert!(unregister(Host::Cursor, home).is_err());
        let inspected = status(Host::Cursor, home);
        assert!(!inspected.config_exists && !inspected.readable && !inspected.registered);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_cursor_and_codex_config_reached_through_host_directory_junctions() {
        let root = tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir(&home).unwrap();

        for (host, directory, filename, contents) in [
            (
                Host::Cursor,
                ".cursor",
                "mcp.json",
                br#"{"mcpServers":{"code-hangar":{"command":"outside"}}}"#.as_slice(),
            ),
            (
                Host::Codex,
                ".codex",
                "config.toml",
                b"[mcp_servers.code-hangar]\ncommand = \"outside\"\n".as_slice(),
            ),
        ] {
            let outside = root.path().join(format!("outside-{}", host.id()));
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join(filename), contents).unwrap();
            let marker = outside.join("sentinel.txt");
            fs::write(&marker, b"outside stays unchanged").unwrap();
            let link = home.join(directory);
            make_test_junction(&outside, &link);

            let inspected = status(host, &home);
            assert!(!inspected.readable && !inspected.registered);
            let before = fs::read(outside.join(filename)).unwrap();
            let register_error = register(host, &home, &spec()).unwrap_err();
            assert!(
                register_error.contains("link, junction"),
                "{register_error}"
            );
            let unregister_error = unregister(host, &home).unwrap_err();
            assert!(
                unregister_error.contains("link, junction"),
                "{unregister_error}"
            );
            assert_eq!(fs::read(outside.join(filename)).unwrap(), before);
            assert_eq!(fs::read(&marker).unwrap(), b"outside stays unchanged");

            remove_test_junction(&link);
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_a_junction_at_the_config_leaf() {
        let root = tempdir().unwrap();
        let home = root.path().join("home");
        let parent = home.join(".cursor");
        let outside = root.path().join("outside-leaf");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir(&outside).unwrap();
        let marker = outside.join("sentinel.txt");
        fs::write(&marker, b"outside stays unchanged").unwrap();
        let path = host_config_path(Host::Cursor, &home);
        make_test_junction(&outside, &path);

        let inspected = status(Host::Cursor, &home);
        assert!(inspected.config_exists);
        assert!(!inspected.readable && !inspected.registered);
        let error = register(Host::Cursor, &home, &spec()).unwrap_err();
        assert!(error.contains("link, junction"), "{error}");
        let error = unregister(Host::Cursor, &home).unwrap_err();
        assert!(error.contains("link, junction"), "{error}");
        assert_eq!(fs::read(&marker).unwrap(), b"outside stays unchanged");

        remove_test_junction(&path);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_junctions_preseeded_at_backup_state_and_temp_sidecars() {
        for suffix in [BACKUP_SUFFIX, STATE_SUFFIX, TEMP_SUFFIX] {
            let root = tempdir().unwrap();
            let home = root.path().join("home");
            let path = host_config_path(Host::Cursor, &home);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let original = br#"{"mcpServers":{},"keep":true}"#;
            fs::write(&path, original).unwrap();
            let outside = root.path().join("outside-sidecar");
            fs::create_dir(&outside).unwrap();
            let marker = outside.join("sentinel.txt");
            fs::write(&marker, b"outside stays unchanged").unwrap();
            let sidecar = sidecar_path(&path, suffix);
            make_test_junction(&outside, &sidecar);

            let error = register(Host::Cursor, &home, &spec()).unwrap_err();
            assert!(error.contains("link, junction"), "{suffix}: {error}");
            assert_eq!(fs::read(&path).unwrap(), original, "{suffix}");
            assert_eq!(
                fs::read(&marker).unwrap(),
                b"outside stays unchanged",
                "{suffix}"
            );

            remove_test_junction(&sidecar);
        }
    }

    #[cfg(windows)]
    #[test]
    fn malformed_or_linked_state_cannot_make_unregister_mutate_the_config() {
        let root = tempdir().unwrap();
        let home = root.path().join("home");
        let path = host_config_path(Host::Cursor, &home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let registered = br#"{"mcpServers":{"code-hangar":{"command":"existing"}},"keep":true}"#;
        fs::write(&path, registered).unwrap();
        let outside = root.path().join("outside-state");
        fs::create_dir(&outside).unwrap();
        let marker = outside.join("sentinel.txt");
        fs::write(&marker, b"outside stays unchanged").unwrap();
        let state = sidecar_path(&path, STATE_SUFFIX);
        make_test_junction(&outside, &state);

        let error = unregister(Host::Cursor, &home).unwrap_err();
        assert!(error.contains("link, junction"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), registered);
        assert_eq!(fs::read(&marker).unwrap(), b"outside stays unchanged");

        remove_test_junction(&state);
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_name_occupant_survives_delete_to_promote_window() {
        let root = tempdir().unwrap();
        let home = root.path().join("home");
        let path = host_config_path(Host::Cursor, &home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = br#"{"mcpServers":{},"owner":"original"}"#;
        let replacement = br#"{"mcpServers":{"other":{"command":"new"}},"owner":"concurrent"}"#;
        fs::write(&path, original).unwrap();

        let expected_path = path.clone();
        set_after_target_delete_hook(move |deleted_path| {
            assert_eq!(deleted_path, expected_path);
            assert!(
                !deleted_path.exists(),
                "the exact old object must be gone before no-replace promotion"
            );
            fs::write(deleted_path, replacement).unwrap();
        });

        let error = register(Host::Cursor, &home, &spec()).unwrap_err();
        assert!(error.contains("atomically save"), "{error}");
        assert_eq!(
            fs::read(&path).unwrap(),
            replacement,
            "the concurrent occupant must never be replaced"
        );

        let backup = sidecar_path(&path, BACKUP_SUFFIX);
        assert_eq!(fs::read(&backup).unwrap(), original);
        let temp = sidecar_path(&path, TEMP_SUFFIX);
        let temp_bytes = fs::read(&temp).expect("the verified temp must remain recoverable");
        assert!(parsed_registered(Format::Json, &temp_bytes).unwrap());
        let state_path = sidecar_path(&path, STATE_SUFFIX);
        let state: RegistrationState =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        assert_eq!(state.registered_hash, bytes_hash(&temp_bytes));
    }

    #[cfg(windows)]
    #[test]
    fn pinned_chain_leaf_and_temp_cannot_be_swapped_until_their_handles_close() {
        let root = tempdir().unwrap();
        let home = root.path().join("home");
        let host_dir = home.join(".cursor");
        let path = host_config_path(Host::Cursor, &home);
        fs::create_dir_all(&host_dir).unwrap();
        fs::write(&path, br#"{"mcpServers":{}}"#).unwrap();

        let files = SecureConfigFiles::open(Host::Cursor, &home, false)
            .unwrap()
            .unwrap();
        let moved_dir = home.join(".cursor-swapped");
        assert!(
            fs::rename(&host_dir, &moved_dir).is_err(),
            "the pinned host directory must deny rename/delete sharing"
        );

        let leaf = files.read_leaf("", true).unwrap().unwrap();
        let moved_leaf = host_dir.join("mcp-swapped.json");
        assert!(
            fs::rename(&path, &moved_leaf).is_err(),
            "the pinned config leaf must deny rename/delete sharing"
        );
        drop(leaf);
        fs::rename(&path, &moved_leaf).unwrap();
        fs::rename(&moved_leaf, &path).unwrap();

        let temp = TempLeaf::create(&files, TEMP_SUFFIX).unwrap();
        let moved_temp = host_dir.join("temp-swapped.json");
        assert!(
            fs::rename(&temp.path, &moved_temp).is_err(),
            "the open temporary file must deny rename/delete sharing"
        );
        let temp_path = temp.path.clone();
        drop(temp);
        assert!(!temp_path.exists());

        drop(files);
        fs::rename(&host_dir, &moved_dir).unwrap();
        fs::rename(&moved_dir, &host_dir).unwrap();
    }

    #[test]
    fn server_spec_debug_redacts_env_values() {
        let secret_token = "super-secret-mcp-token-1234567890";
        let spec = ServerSpec {
            command: r"C:\Program Files\Code Hangar\code-hangar-mcp.exe".to_string(),
            args: vec!["--stdio".to_string()],
            env: vec![
                ("CODEHANGAR_MCP_TOKEN".to_string(), secret_token.to_string()),
                (
                    "CODEHANGAR_DB".to_string(),
                    r"C:\data\hangar.db".to_string(),
                ),
            ],
            startup_timeout_sec: 30,
        };
        let rendered = format!("{spec:?}");
        assert!(
            !rendered.contains(secret_token),
            "ServerSpec Debug output must never leak secret env values: {rendered}"
        );
        assert!(
            !rendered.contains(r"C:\data\hangar.db"),
            "ServerSpec Debug output must redact all env values: {rendered}"
        );
        assert!(rendered.contains("CODEHANGAR_MCP_TOKEN"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
    }
}
