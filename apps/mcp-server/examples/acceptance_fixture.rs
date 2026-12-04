#![cfg(windows)]

//! Acceptance-only MCP lifecycle harness.
//!
//! The production sidecar never accepts an arbitrary catalog. This example can
//! serve one synthetic catalog, but only after binding every action to a fresh,
//! fixed-local fixture, exact executables/configs, and a database-backed one-shot
//! capability. It is deliberately absent from the shipped sidecar.

use std::collections::{BTreeSet, HashSet};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Deref;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hangar_agent::{AgentMethod, AgentRequest, PROTOCOL_VERSION};
use hangar_api::key_requests::{wipe_json, WipedOnDrop};
use hangar_api::{pin_existing_connector_catalog, AppState};
use hangar_appconfig::{Host, ServerSpec};
use hangar_mcp::ConnectedAppServer;
use serde_json::{json, Map, Value};
use toml_edit::{DocumentMut, Item};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileInformationByHandle, GetVolumePathNameW, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const FIXTURE_FILE: &str = "fixture.json";
const FIXTURE_SCHEMA_VERSION: u64 = 4;
const REPORT_SCHEMA_VERSION: u64 = 2;
const MAX_FIXTURE_BYTES: u64 = 1024 * 1024;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MARKER_PREFIX: &str = "CodeHangar MCP acceptance ";
const OPEN_NO_RECALL: u32 = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
const DRIVE_FIXED_LOCAL: u32 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileIdentity {
    volume: u32,
    file: u64,
}

struct LockedFile {
    path: PathBuf,
    file: File,
    identity: FileIdentity,
    length: u64,
    links: u32,
    require_single_link: bool,
    require_stable_length: bool,
}

impl LockedFile {
    fn open(path: &Path, writable: bool, share_write: bool) -> Result<Self, String> {
        Self::open_with_policy(path, writable, share_write, true, true)
    }

    fn open_executable(path: &Path) -> Result<Self, String> {
        // Cargo's final binary and its deps artifact are normally hard links to
        // the same file. Hold a deny-write/delete handle for the entire action
        // and reject any link-count change instead of requiring one link here.
        Self::open_with_policy(path, false, false, false, true)
    }

    fn open_mutable_database(path: &Path) -> Result<Self, String> {
        // SQLite/SQLCipher may legitimately grow the catalog while it records
        // acceptance audit rows. Keep identity, path, no-follow and single-link
        // checks stable while allowing those in-place writes.
        Self::open_with_policy(path, false, true, true, false)
    }

    fn open_with_policy(
        path: &Path,
        writable: bool,
        share_write: bool,
        require_single_link: bool,
        require_stable_length: bool,
    ) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(writable)
            .share_mode(FILE_SHARE_READ | if share_write { FILE_SHARE_WRITE } else { 0 })
            .custom_flags(OPEN_NO_RECALL);
        let file = options
            .open(path)
            .map_err(|error| format!("could not pin {}: {error}", path.display()))?;
        let (identity, is_directory, blocked, links, length) = handle_characteristics(&file)?;
        if is_directory || blocked || links == 0 || (require_single_link && links != 1) {
            return Err(format!(
                "{} must be one plain, local{} file",
                path.display(),
                if require_single_link {
                    ", single-link"
                } else {
                    ""
                },
            ));
        }
        let locked = Self {
            path: path.to_path_buf(),
            file,
            identity,
            length,
            links,
            require_single_link,
            require_stable_length,
        };
        locked.verify()?;
        Ok(locked)
    }

    fn verify(&self) -> Result<(), String> {
        require_plain_path_entry(&self.path, false)?;
        let (identity, is_directory, blocked, links, length) = handle_characteristics(&self.file)?;
        if identity != self.identity
            || is_directory
            || blocked
            || links != self.links
            || (self.require_single_link && links != 1)
            || (self.require_stable_length && length != self.length)
        {
            return Err(format!(
                "{} changed while the MCP acceptance harness held it",
                self.path.display()
            ));
        }
        Ok(())
    }

    fn read_bounded(&mut self, maximum: u64) -> Result<Vec<u8>, String> {
        self.verify()?;
        if self.length == 0 || self.length > maximum {
            return Err(format!("{} has an invalid size", self.path.display()));
        }
        self.file.seek(SeekFrom::Start(0)).map_err(to_message)?;
        let mut bytes = Vec::with_capacity(self.length as usize);
        Read::by_ref(&mut self.file)
            .take(maximum + 1)
            .read_to_end(&mut bytes)
            .map_err(to_message)?;
        self.file.seek(SeekFrom::Start(0)).map_err(to_message)?;
        if bytes.len() as u64 != self.length {
            return Err(format!("{} changed while it was read", self.path.display()));
        }
        Ok(bytes)
    }

    fn blake3(&mut self) -> Result<String, String> {
        self.verify()?;
        self.file.seek(SeekFrom::Start(0)).map_err(to_message)?;
        let mut hasher = blake3::Hasher::new();
        let mut buffer = [0_u8; 1024 * 1024];
        let mut total = 0_u64;
        loop {
            let read = self.file.read(&mut buffer).map_err(to_message)?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            hasher.update(&buffer[..read]);
        }
        self.file.seek(SeekFrom::Start(0)).map_err(to_message)?;
        if total != self.length {
            return Err(format!(
                "{} changed while it was hashed",
                self.path.display()
            ));
        }
        Ok(hasher.finalize().to_hex().to_string())
    }
}

struct LockedDirectory {
    path: PathBuf,
    file: File,
    identity: FileIdentity,
}

struct WipedJson(Value);

impl Deref for WipedJson {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for WipedJson {
    fn drop(&mut self) {
        wipe_json(&mut self.0);
    }
}

impl LockedDirectory {
    fn open(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | OPEN_NO_RECALL);
        let file = options
            .open(path)
            .map_err(|error| format!("could not pin directory {}: {error}", path.display()))?;
        let (identity, is_directory, blocked, _, _) = handle_characteristics(&file)?;
        if !is_directory || blocked {
            return Err(format!(
                "{} must be a plain local directory",
                path.display()
            ));
        }
        let pinned = Self {
            path: path.to_path_buf(),
            file,
            identity,
        };
        pinned.verify()?;
        Ok(pinned)
    }

    fn verify(&self) -> Result<(), String> {
        require_plain_path_entry(&self.path, true)?;
        let (identity, is_directory, blocked, _, _) = handle_characteristics(&self.file)?;
        if identity != self.identity || !is_directory || blocked {
            return Err(format!(
                "{} changed while the MCP acceptance harness held it",
                self.path.display()
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct FixtureClient {
    host: Host,
    agent_id: i64,
    agent_name: String,
    token: WipedOnDrop<String>,
    config_path: PathBuf,
}

struct ValidatedFixture {
    fixture_path: PathBuf,
    root: PathBuf,
    home: PathBuf,
    db_path: PathBuf,
    sentinel: String,
    activity_floor: i64,
    marker_agent_id: i64,
    marker_capability: WipedOnDrop<String>,
    clients: Vec<FixtureClient>,
    fixture_lock: LockedFile,
    config_locks: Vec<LockedFile>,
    db_lock: LockedFile,
    server_lock: LockedFile,
    harness_lock: LockedFile,
    directory_locks: Vec<LockedDirectory>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ValidationMode {
    Active,
    DisconnectResume,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConfigExpectation {
    Registered,
    Either,
}

struct VerifiedConfigState {
    locks: Vec<LockedFile>,
    registration: Vec<(Host, bool)>,
}

struct FixtureBindingInput<'a> {
    root: &'a Path,
    db_path: &'a Path,
    server: &'a Path,
    harness: &'a Path,
    server_hash: &'a str,
    harness_hash: &'a str,
    sentinel: &'a str,
    project_id: i64,
    project_name: &'a str,
    activity_floor: i64,
    clients_blake3: &'a str,
    nonce: &'a str,
}

impl ValidatedFixture {
    fn verify_locks(&self) -> Result<(), String> {
        self.fixture_lock.verify()?;
        self.db_lock.verify()?;
        self.server_lock.verify()?;
        self.harness_lock.verify()?;
        for lock in &self.config_locks {
            lock.verify()?;
        }
        for lock in &self.directory_locks {
            lock.verify()?;
        }
        Ok(())
    }

    fn release_config_locks(&mut self) {
        self.config_locks.clear();
    }

    fn destroy_secret_fixture(mut self) -> Result<(), String> {
        self.verify_locks()?;
        let replacement =
            format!("{{\"schemaVersion\":{FIXTURE_SCHEMA_VERSION},\"status\":\"disconnected\"}}\n");
        self.fixture_lock
            .file
            .seek(SeekFrom::Start(0))
            .map_err(to_message)?;
        let mut remaining = self.fixture_lock.length;
        let zeroes = [0_u8; 8192];
        while remaining > 0 {
            let count = usize::try_from(remaining.min(zeroes.len() as u64)).unwrap_or(zeroes.len());
            self.fixture_lock
                .file
                .write_all(&zeroes[..count])
                .map_err(to_message)?;
            remaining -= count as u64;
        }
        self.fixture_lock.file.sync_all().map_err(to_message)?;
        self.fixture_lock.file.set_len(0).map_err(to_message)?;
        self.fixture_lock
            .file
            .seek(SeekFrom::Start(0))
            .map_err(to_message)?;
        self.fixture_lock
            .file
            .write_all(replacement.as_bytes())
            .map_err(to_message)?;
        self.fixture_lock.file.sync_all().map_err(to_message)?;
        let fixture_path = self.fixture_path.clone();
        drop(self);
        fs::remove_file(&fixture_path).map_err(|error| {
            format!(
                "the token-free fixture marker could not be removed at {}: {error}",
                fixture_path.display()
            )
        })
    }
}

fn main() {
    // This acceptance-only path exercises the encrypted catalog, three config
    // parsers and the MCP transport in one process. Use an explicit worker stack
    // instead of depending on Windows' smaller executable default.
    let result = thread::Builder::new()
        .name("codehangar-mcp-acceptance".to_string())
        .stack_size(8 * 1024 * 1024)
        .spawn(run)
        .map_err(to_message)
        .and_then(|worker| {
            worker
                .join()
                .map_err(|_| "acceptance worker stopped unexpectedly".to_string())
        })
        .and_then(|result| result);
    if let Err(error) = result {
        eprintln!("MCP acceptance fixture failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [action, root, server] if action == "prepare" => prepare(Path::new(root), Path::new(server)),
        [action, fixture] if action == "audit" => audit(Path::new(fixture)),
        [action, fixture, host, methods @ ..]
            if action == "audit-host" && !methods.is_empty() =>
        {
            audit_host(Path::new(fixture), host, methods)
        }
        [action, fixture, host] if action == "serve" => serve(Path::new(fixture), host),
        [action, fixture] if action == "disconnect" => disconnect(Path::new(fixture)),
        _ => Err(
            "usage: acceptance_fixture prepare <absent-root> <server-exe> | serve <fixture.json> <host> | audit <fixture.json> | audit-host <fixture.json> <host> <method...> | disconnect <fixture.json>"
                .to_string(),
        ),
    }
}

fn prepare(root: &Path, server: &Path) -> Result<(), String> {
    prepare_inner(root, server, None)
}

fn prepare_inner(root: &Path, server: &Path, fail_after_host: Option<usize>) -> Result<(), String> {
    let root = normalize_absent_root(root)?;
    let parent = root
        .parent()
        .ok_or_else(|| "fixture root has no parent".to_string())?;
    let mut directory_locks = pin_fixed_local_directory_chain(parent)?;
    if fs::symlink_metadata(&root).is_ok() {
        return Err(format!(
            "fixture root must be absent (CreateNew only): {}",
            root.display()
        ));
    }
    fs::create_dir(&root).map_err(|error| {
        format!(
            "could not create the absent fixture root {}: {error}",
            root.display()
        )
    })?;
    directory_locks.push(LockedDirectory::open(&root)?);
    ensure_fixed_local(&root)?;

    if !server.is_absolute() {
        return Err("server executable path must be absolute".to_string());
    }
    let server = absolute(server)?;
    if server.file_name().and_then(|name| name.to_str()) != Some(hangar_appconfig::SERVER_EXE_NAME)
    {
        return Err(format!(
            "expected {}, got {}",
            hangar_appconfig::SERVER_EXE_NAME,
            server.display()
        ));
    }
    let mut server_lock = LockedFile::open_executable(&server)?;
    let server_blake3 = server_lock.blake3()?;
    let acceptance_harness = absolute(&env::current_exe().map_err(to_message)?)?;
    let harness_name = acceptance_harness
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let harness_identity_valid = harness_name == "acceptance_fixture.exe"
        || (cfg!(test)
            && harness_name.starts_with("acceptance_fixture-")
            && harness_name.ends_with(".exe"));
    if !harness_identity_valid {
        return Err("the MCP acceptance harness executable identity is invalid".to_string());
    }
    let mut harness_lock = LockedFile::open_executable(&acceptance_harness)?;
    let harness_blake3 = harness_lock.blake3()?;

    let home = root.join("home");
    create_new_plain_directory(&home, &mut directory_locks)?;
    create_new_plain_directory(&home.join(".cursor"), &mut directory_locks)?;
    create_new_plain_directory(&home.join(".codex"), &mut directory_locks)?;
    let db_path = root.join("codehangar.sqlite3");
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(to_message)?
        .as_millis();
    let sentinel = format!("CODEHANGAR_SENTINEL_{timestamp_ms}");
    seed_sentinel_configs(&home, &sentinel)?;

    let state = AppState::open(&db_path)?;
    wait_for_ready(&state)?;
    hangar_api::start_local_automation(&state)?;
    let project = hangar_api::projects_list(&state)?
        .into_iter()
        .next()
        .ok_or_else(|| "fixture database contains no project".to_string())?;
    let activity_floor = max_activity_id(&state)?;
    let nonce = hangar_agent::random_token(16)?;

    let baseline_enabled_ids: HashSet<i64> = hangar_api::automation_agents(&state)?
        .into_iter()
        .filter(|agent| agent.enabled)
        .map(|agent| agent.id)
        .collect();
    if !baseline_enabled_ids.is_empty() {
        return Err(
            "a new synthetic catalog unexpectedly contains enabled credentials".to_string(),
        );
    }

    let mut created_agent_ids = Vec::new();
    let transaction = (|| -> Result<(), String> {
        let mut fixture_clients = Vec::new();
        for (index, host) in Host::ALL.into_iter().enumerate() {
            let credential = hangar_api::automation_register(
                &state,
                host.label().to_string(),
                vec!["read_structure".to_string()],
                vec![project.id],
            )?;
            created_agent_ids.push(credential.agent.id);
            let spec = fixture_server_spec(&server, &db_path, &credential.token);
            hangar_appconfig::register(host, &home, &spec)
                .map_err(|error| format!("{} registration failed: {error}", host.label()))?;
            if fail_after_host == Some(index + 1) {
                return Err("injected partial prepare failure".to_string());
            }
            fixture_clients.push(FixtureClient {
                host,
                agent_id: credential.agent.id,
                agent_name: credential.agent.name,
                token: WipedOnDrop::new(credential.token),
                config_path: hangar_appconfig::host_config_path(host, &home),
            });
        }
        let clients_blake3 = fixture_clients_blake3(&fixture_clients)?;
        let binding = fixture_binding(FixtureBindingInput {
            root: &root,
            db_path: &db_path,
            server: &server,
            harness: &acceptance_harness,
            server_hash: &server_blake3,
            harness_hash: &harness_blake3,
            sentinel: &sentinel,
            project_id: project.id,
            project_name: &project.name,
            activity_floor,
            clients_blake3: &clients_blake3,
            nonce: &nonce,
        })?;
        let marker_name = format!("{MARKER_PREFIX}{}", &binding[..32]);
        let marker = hangar_api::automation_register(
            &state,
            marker_name.clone(),
            vec!["read_structure".to_string()],
            vec![project.id],
        )?;
        created_agent_ids.push(marker.agent.id);

        let mut clients = Map::new();
        for client in &fixture_clients {
            clients.insert(
                client.host.id().to_string(),
                json!({
                    "agentId": client.agent_id,
                    "agentName": client.agent_name,
                    "token": client.token.as_str(),
                    "configPath": client.config_path,
                }),
            );
        }
        let fixture = WipedJson(json!({
            "schemaVersion": FIXTURE_SCHEMA_VERSION,
            "root": root,
            "home": home,
            "dbPath": db_path,
            "serverPath": server,
            "acceptanceHarnessPath": acceptance_harness,
            "serverBlake3": server_blake3,
            "acceptanceHarnessBlake3": harness_blake3,
            "sentinel": sentinel,
            "activityFloor": activity_floor,
            "project": { "id": project.id, "name": project.name },
            "marker": {
                "agentId": marker.agent.id,
                "agentName": marker.agent.name,
                "capability": marker.token,
                "nonce": nonce,
                "bindingBlake3": binding,
                "clientsBlake3": clients_blake3,
            },
            "clients": Value::Object(clients),
        }));
        let parsed_clients = fixture_clients_from_value(&fixture, &home, false)?;
        verify_config_state(
            &home,
            &sentinel,
            &server,
            &db_path,
            &parsed_clients,
            ConfigExpectation::Registered,
        )?;
        write_json_create_new(&root.join(FIXTURE_FILE), &fixture)?;
        if fail_after_host == Some(0) {
            return Err("injected post-write prepare failure".to_string());
        }
        server_lock.verify()?;
        harness_lock.verify()?;
        for directory in &directory_locks {
            directory.verify()?;
        }
        Ok(())
    })();

    match transaction {
        Ok(()) => {
            println!(
                "Prepared MCP acceptance fixture at {}",
                root.join(FIXTURE_FILE).display()
            );
            Ok(())
        }
        Err(primary) => {
            let mut rollback_errors = Vec::new();
            let fixture_path = root.join(FIXTURE_FILE);
            if fs::symlink_metadata(&fixture_path).is_ok() {
                if let Err(error) = wipe_and_remove_secret_file(&fixture_path) {
                    rollback_errors.push(format!("fixture secret cleanup: {error}"));
                }
            }
            for host in Host::ALL.into_iter().rev() {
                let status = hangar_appconfig::status(host, &home);
                if !status.readable {
                    rollback_errors.push(format!(
                        "{} config rollback could not inspect the isolated config",
                        host.label()
                    ));
                    continue;
                }
                if status.registered {
                    match hangar_appconfig::unregister(host, &home) {
                        Ok(true) => {}
                        Ok(false) => rollback_errors.push(format!(
                            "{} config rollback did not remove the registration",
                            host.label()
                        )),
                        Err(error) => rollback_errors
                            .push(format!("{} config rollback: {error}", host.label())),
                    }
                }
            }
            let mut rollback_agent_ids: Vec<i64> = hangar_api::automation_agents(&state)
                .unwrap_or_default()
                .into_iter()
                .filter(|agent| agent.enabled && !baseline_enabled_ids.contains(&agent.id))
                .map(|agent| agent.id)
                .collect();
            for agent_id in created_agent_ids {
                if !baseline_enabled_ids.contains(&agent_id)
                    && !rollback_agent_ids.contains(&agent_id)
                {
                    rollback_agent_ids.push(agent_id);
                }
            }
            rollback_agent_ids.sort_unstable();
            rollback_agent_ids.dedup();
            for agent_id in rollback_agent_ids.iter().rev() {
                match hangar_api::automation_revoke(&state, *agent_id) {
                    Ok(true) => {}
                    Ok(false) => rollback_errors.push(format!("agent {agent_id} was not revoked")),
                    Err(error) => rollback_errors.push(format!("agent {agent_id} revoke: {error}")),
                }
            }
            if let Err(error) = verify_config_state_unregistered(&home, &sentinel) {
                rollback_errors.push(error);
            }
            let enabled_created: Vec<i64> = hangar_api::automation_agents(&state)
                .unwrap_or_default()
                .into_iter()
                .filter(|agent| agent.enabled && !baseline_enabled_ids.contains(&agent.id))
                .map(|agent| agent.id)
                .collect();
            if !enabled_created.is_empty() {
                rollback_errors.push(format!(
                    "enabled fixture credentials remain: {enabled_created:?}"
                ));
            }
            if rollback_errors.is_empty() {
                Err(format!(
                    "{primary}; all fixture registrations and credentials were rolled back"
                ))
            } else {
                Err(format!(
                    "{primary}; rollback failed closed: {}",
                    rollback_errors.join(" | ")
                ))
            }
        }
    }
}

fn serve(fixture_path: &Path, host_id: &str) -> Result<(), String> {
    let host = host_from_id(host_id)?;
    let validated = validate_fixture(fixture_path, false, ValidationMode::Active)?;
    let client = validated
        .clients
        .iter()
        .find(|client| client.host == host)
        .ok_or_else(|| format!("fixture has no client for {host_id}"))?;
    let token = WipedOnDrop::new(client.token.as_str().to_string());
    validated.verify_locks()?;
    let catalog = pin_existing_connector_catalog(&validated.db_path)?;
    let state = AppState::open_connected_app(&catalog, token.as_str())?;
    wait_for_ready(&state)?;
    validated.verify_locks()?;
    ConnectedAppServer::new(state, token)
        .run_stdio()
        .map_err(|error| format!("stdio transport failed: {error}"))
}

fn audit(fixture_path: &Path) -> Result<(), String> {
    let validated = validate_fixture(fixture_path, false, ValidationMode::Active)?;
    let state = AppState::open(&validated.db_path)?;
    wait_for_ready(&state)?;
    let activity = hangar_api::automation_activity(&state, Some(1000))?;
    let mut host_results = Map::new();
    let mut missing_reads = Vec::new();
    for client in &validated.clients {
        let read = activity.iter().find(|entry| {
            entry.id > validated.activity_floor
                && entry.agent_id == Some(client.agent_id)
                && entry.agent_name.as_deref() == Some(client.agent_name.as_str())
                && entry.method == "list_catalog"
                && entry.status == "allowed"
        });
        host_results.insert(
            client.host.id().to_string(),
            json!({
                "agentName": client.agent_name,
                "listCatalogAllowed": read.is_some(),
                "activityId": read.map(|entry| entry.id),
                "createdAt": read.map(|entry| entry.created_at.clone()),
            }),
        );
        if read.is_none() {
            missing_reads.push(client.host.id().to_string());
        }
    }
    let pass = missing_reads.is_empty();
    let report = json!({
        "schemaVersion": REPORT_SCHEMA_VERSION,
        "status": if pass { "PASS" } else { "FAIL" },
        "fixtureRoot": validated.root,
        "missingReads": missing_reads,
        "clients": Value::Object(host_results),
    });
    validated.verify_locks()?;
    let output = validated.root.join("mcp-audit.json");
    write_json_create_new(&output, &report)?;
    if !pass {
        return Err("one or more hosts have no allowed list_catalog audit entry".to_string());
    }
    println!("MCP client reads verified at {}", output.display());
    Ok(())
}

fn audit_host(
    fixture_path: &Path,
    host_id: &str,
    required_methods: &[String],
) -> Result<(), String> {
    let host = host_from_id(host_id)?;
    let allowed: BTreeSet<&str> = ["list_catalog", "project_context"].into_iter().collect();
    let requested: BTreeSet<&str> = required_methods.iter().map(String::as_str).collect();
    if requested.len() != required_methods.len()
        || requested != allowed
        || required_methods.len() != 2
    {
        return Err("audit-host requires exactly list_catalog and project_context".to_string());
    }
    let validated = validate_fixture(fixture_path, false, ValidationMode::Active)?;
    let client = validated
        .clients
        .iter()
        .find(|client| client.host == host)
        .ok_or_else(|| format!("fixture has no client for {host_id}"))?;
    let state = AppState::open(&validated.db_path)?;
    wait_for_ready(&state)?;
    let activity = hangar_api::automation_activity(&state, Some(1000))?;
    let mut method_results = Map::new();
    let mut missing = Vec::new();
    for method in required_methods {
        let read = activity.iter().find(|entry| {
            entry.id > validated.activity_floor
                && entry.agent_id == Some(client.agent_id)
                && entry.agent_name.as_deref() == Some(client.agent_name.as_str())
                && entry.method == *method
                && entry.status == "allowed"
        });
        method_results.insert(
            method.clone(),
            json!({
                "allowed": read.is_some(),
                "activityId": read.map(|entry| entry.id),
                "createdAt": read.map(|entry| entry.created_at.clone()),
            }),
        );
        if read.is_none() {
            missing.push(method.clone());
        }
    }
    let pass = missing.is_empty();
    let report = json!({
        "schemaVersion": REPORT_SCHEMA_VERSION,
        "status": if pass { "PASS" } else { "FAIL" },
        "fixtureRoot": validated.root,
        "host": host_id,
        "agentName": client.agent_name,
        "requiredMethods": required_methods,
        "missingMethods": missing,
        "methods": Value::Object(method_results),
    });
    validated.verify_locks()?;
    let output = validated.root.join(format!("mcp-audit-{host_id}.json"));
    write_json_create_new(&output, &report)?;
    if !pass {
        return Err(format!(
            "{host_id} did not complete both required MCP methods"
        ));
    }
    println!("MCP methods for {host_id} verified at {}", output.display());
    Ok(())
}

fn disconnect(fixture_path: &Path) -> Result<(), String> {
    disconnect_inner(fixture_path, None, false)
}

fn disconnect_inner(
    fixture_path: &Path,
    fail_after_client_revoke: Option<usize>,
    fail_after_marker_revoke: bool,
) -> Result<(), String> {
    let mut validated = validate_fixture(fixture_path, true, ValidationMode::DisconnectResume)?;
    let state = AppState::open(&validated.db_path)?;
    wait_for_ready(&state)?;
    validated.verify_locks()?;

    // appconfig reacquires each released config through its own pinned,
    // no-follow, single-link mutation protocol. Every other fixture object stays
    // locked continuously.
    validated.release_config_locks();
    for client in &validated.clients {
        let status = hangar_appconfig::status(client.host, &validated.home);
        if !status.readable {
            return Err(format!(
                "{} config became unreadable during disconnect",
                client.host.label()
            ));
        }
        if status.registered
            && !hangar_appconfig::unregister(client.host, &validated.home)
                .map_err(|error| format!("{} unregister failed: {error}", client.host.label()))?
        {
            return Err(format!(
                "{} config did not contain the exact registered entry",
                client.host.label()
            ));
        }
    }
    verify_config_state_unregistered(&validated.home, &validated.sentinel)?;

    let mut host_results = Map::new();
    let mut revoked_this_run = 0_usize;
    for client in &validated.clients {
        let agent = hangar_api::automation_agents(&state)?
            .into_iter()
            .find(|agent| agent.id == client.agent_id)
            .ok_or_else(|| format!("{} credential record is missing", client.host.label()))?;
        let revoked = if agent.enabled {
            let revoked = hangar_api::automation_revoke(&state, client.agent_id)?;
            if revoked {
                revoked_this_run += 1;
            }
            revoked
        } else {
            true
        };
        let denied = !hangar_api::dispatch_agent_request(
            &state,
            AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: format!("revoked-{}", client.host.id()),
                token: Some(client.token.as_str().to_string()),
                method: AgentMethod::ListCatalog,
                params: json!({}),
            },
        )
        .ok;
        if !revoked || !denied {
            return Err(format!(
                "{} credential cleanup incomplete: revoked={revoked}, oldTokenDenied={denied}",
                client.host.label()
            ));
        }
        if fail_after_client_revoke == Some(revoked_this_run) {
            return Err("injected partial disconnect after client revoke".to_string());
        }
        host_results.insert(
            client.host.id().to_string(),
            json!({
                "credentialRevoked": true,
                "configEntryRemoved": true,
                "oldTokenDenied": true,
            }),
        );
    }

    // Consume the synthetic-catalog capability last. Until then a failed cleanup
    // can be retried. Afterwards every stale or relocated fixture fails closed.
    let marker = hangar_api::automation_agents(&state)?
        .into_iter()
        .find(|agent| agent.id == validated.marker_agent_id)
        .ok_or_else(|| "the one-shot fixture capability record is missing".to_string())?;
    if marker.enabled && !hangar_api::automation_revoke(&state, validated.marker_agent_id)? {
        return Err("the one-shot acceptance capability was not consumed".to_string());
    }
    if fail_after_marker_revoke {
        return Err("injected partial disconnect after marker revoke".to_string());
    }
    let marker_denied = !hangar_api::dispatch_agent_request(
        &state,
        AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "acceptance-capability-consumed".to_string(),
            token: Some(validated.marker_capability.as_str().to_string()),
            method: AgentMethod::ListCatalog,
            params: json!({}),
        },
    )
    .ok;
    if !marker_denied {
        return Err("the consumed acceptance capability still authenticates".to_string());
    }
    let enabled_ids: Vec<i64> = hangar_api::automation_agents(&state)?
        .into_iter()
        .filter(|agent| agent.enabled)
        .map(|agent| agent.id)
        .collect();
    if !enabled_ids.is_empty() {
        return Err(format!(
            "fixture still has enabled agents after disconnect: {enabled_ids:?}"
        ));
    }

    let root = validated.root.clone();
    let report = json!({
        "schemaVersion": REPORT_SCHEMA_VERSION,
        "status": "PASS",
        "fixtureRoot": root,
        "sentinelPreserved": true,
        "enabledAgents": 0,
        "oneShotCapabilityConsumed": true,
        "fixtureSecretsRemoved": true,
        "clients": Value::Object(host_results),
    });
    let output = root.join("mcp-disconnect.json");
    validated.destroy_secret_fixture()?;
    write_json_create_new(&output, &report)?;
    println!(
        "MCP clients disconnected and revoked at {}",
        output.display()
    );
    Ok(())
}

/// Shared validator used by serve, audit, audit-host and disconnect. It rejects
/// a production catalog, copied/forged fixture, replay after disconnect, path
/// relocation, executable swap, host-config drift, junction, hard link, or
/// additional enabled credential before any action-specific work occurs.
fn validate_fixture(
    fixture_path: &Path,
    writable_fixture: bool,
    mode: ValidationMode,
) -> Result<ValidatedFixture, String> {
    if !fixture_path.is_absolute() {
        return Err("fixture path must be absolute".to_string());
    }
    let fixture_path = absolute(fixture_path)?;
    if fixture_path.file_name().and_then(|name| name.to_str()) != Some(FIXTURE_FILE) {
        return Err("fixture path must name the exact fixture.json leaf".to_string());
    }
    let root = fixture_path
        .parent()
        .ok_or_else(|| "fixture path has no parent".to_string())?
        .to_path_buf();
    let mut directory_locks = pin_fixed_local_directory_chain(&root)?;
    let mut fixture_lock = LockedFile::open(&fixture_path, writable_fixture, false)?;
    let fixture = WipedJson(read_canonical_json(&mut fixture_lock, MAX_FIXTURE_BYTES)?);
    exact_keys(
        object(&fixture, "fixture")?,
        &[
            "schemaVersion",
            "root",
            "home",
            "dbPath",
            "serverPath",
            "acceptanceHarnessPath",
            "serverBlake3",
            "acceptanceHarnessBlake3",
            "sentinel",
            "activityFloor",
            "project",
            "marker",
            "clients",
        ],
        "fixture",
    )?;
    if fixture.get("schemaVersion").and_then(Value::as_u64) != Some(FIXTURE_SCHEMA_VERSION) {
        return Err(format!(
            "fixture schemaVersion must be {FIXTURE_SCHEMA_VERSION}"
        ));
    }
    let declared_root = fixture_path_value(&fixture, "root")?;
    ensure_same_existing_path(&declared_root, &root, "fixture root")?;
    let home = fixture_path_value(&fixture, "home")?;
    ensure_same_existing_path(&home, &root.join("home"), "fixture home")?;
    let db_path = fixture_path_value(&fixture, "dbPath")?;
    ensure_same_existing_path(
        &db_path,
        &root.join("codehangar.sqlite3"),
        "fixture database",
    )?;
    let server_path = fixture_path_value(&fixture, "serverPath")?;
    if server_path.file_name().and_then(|name| name.to_str())
        != Some(hangar_appconfig::SERVER_EXE_NAME)
    {
        return Err("fixture server executable identity is invalid".to_string());
    }
    let harness_path = fixture_path_value(&fixture, "acceptanceHarnessPath")?;
    ensure_same_existing_path(
        &harness_path,
        &env::current_exe().map_err(to_message)?,
        "acceptance harness executable",
    )?;

    let db_lock = LockedFile::open_mutable_database(&db_path)?;
    let mut server_lock = LockedFile::open_executable(&server_path)?;
    let mut harness_lock = LockedFile::open_executable(&harness_path)?;
    let server_hash = server_lock.blake3()?;
    let harness_hash = harness_lock.blake3()?;
    if fixture_string(&fixture, "serverBlake3")? != server_hash
        || fixture_string(&fixture, "acceptanceHarnessBlake3")? != harness_hash
    {
        return Err("fixture executable identity hashes do not match the locked bytes".to_string());
    }
    db_lock.verify()?;

    let sentinel = fixture_string(&fixture, "sentinel")?.to_string();
    let suffix = sentinel
        .strip_prefix("CODEHANGAR_SENTINEL_")
        .ok_or_else(|| "fixture sentinel is invalid".to_string())?;
    if suffix.is_empty()
        || suffix.len() > 24
        || !suffix.chars().all(|character| character.is_ascii_digit())
    {
        return Err("fixture sentinel is invalid".to_string());
    }
    let project = fixture
        .get("project")
        .ok_or_else(|| "fixture is missing project".to_string())?;
    exact_keys(object(project, "project")?, &["id", "name"], "project")?;
    let project_id = project
        .get("id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
        .ok_or_else(|| "fixture project id is invalid".to_string())?;
    let project_name = strict_text(project, "name", 256)?.to_string();
    let activity_floor = fixture
        .get("activityFloor")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| "fixture activityFloor is invalid".to_string())?;
    let clients = fixture_clients_from_value(&fixture, &home, true)?;
    let clients_blake3 = fixture_clients_blake3(&clients)?;

    let marker = fixture
        .get("marker")
        .ok_or_else(|| "fixture is missing marker".to_string())?;
    exact_keys(
        object(marker, "marker")?,
        &[
            "agentId",
            "agentName",
            "capability",
            "nonce",
            "bindingBlake3",
            "clientsBlake3",
        ],
        "marker",
    )?;
    let marker_agent_id = marker
        .get("agentId")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
        .ok_or_else(|| "fixture marker agent id is invalid".to_string())?;
    let marker_name = strict_text(marker, "agentName", 80)?;
    let marker_capability = WipedOnDrop::new(strict_secret(marker, "capability")?.to_string());
    let nonce = strict_secret(marker, "nonce")?;
    if marker_capability.as_str() == nonce
        || clients.iter().any(|client| {
            client.token.as_str() == marker_capability.as_str() || client.token.as_str() == nonce
        })
    {
        return Err(
            "fixture capability, nonce and client credentials must be distinct".to_string(),
        );
    }
    let binding = strict_hex(marker, "bindingBlake3", 64)?;
    let declared_clients_blake3 = strict_hex(marker, "clientsBlake3", 64)?;
    if declared_clients_blake3 != clients_blake3 {
        return Err("fixture client declarations do not match the sealed digest".to_string());
    }
    let expected_binding = fixture_binding(FixtureBindingInput {
        root: &root,
        db_path: &db_path,
        server: &server_path,
        harness: &harness_path,
        server_hash: &server_hash,
        harness_hash: &harness_hash,
        sentinel: &sentinel,
        project_id,
        project_name: &project_name,
        activity_floor,
        clients_blake3: &clients_blake3,
        nonce,
    })?;
    if binding != expected_binding
        || marker_name != format!("{MARKER_PREFIX}{}", &expected_binding[..32])
    {
        return Err(
            "fixture marker is not bound to this exact synthetic catalog location".to_string(),
        );
    }

    let state = AppState::open(&db_path)?;
    wait_for_ready(&state)?;
    let catalog_project = hangar_api::projects_list(&state)?
        .into_iter()
        .find(|candidate| candidate.id == project_id)
        .ok_or_else(|| "fixture project does not exist in the synthetic catalog".to_string())?;
    if catalog_project.name != project_name {
        return Err("fixture project name does not match the synthetic catalog".to_string());
    }
    let agents = hangar_api::automation_agents(&state)?;
    let expected_ids: HashSet<i64> = clients
        .iter()
        .map(|client| client.agent_id)
        .chain(std::iter::once(marker_agent_id))
        .collect();
    if expected_ids.len() != Host::ALL.len() + 1
        || agents.len() != expected_ids.len()
        || agents.iter().any(|agent| !expected_ids.contains(&agent.id))
    {
        return Err("catalog contains credential records outside the sealed fixture".to_string());
    }
    let marker_agent = agents
        .iter()
        .find(|agent| agent.id == marker_agent_id)
        .ok_or_else(|| "one-shot fixture capability record is missing".to_string())?;
    if marker_agent.name != marker_name
        || marker_agent.scopes != ["read_structure".to_string()]
        || marker_agent.project_ids != [project_id]
    {
        return Err("catalog marker agent does not match the sealed fixture".to_string());
    }
    for client in &clients {
        let agent = agents
            .iter()
            .find(|agent| agent.id == client.agent_id)
            .ok_or_else(|| format!("{} fixture credential is missing", client.host.label()))?;
        if agent.name != client.agent_name
            || agent.scopes != ["read_structure".to_string()]
            || agent.project_ids != [project_id]
        {
            return Err(format!(
                "{} fixture credential changed",
                client.host.label()
            ));
        }
    }

    if mode == ValidationMode::Active && agents.iter().any(|agent| !agent.enabled) {
        return Err(
            "one or more sealed fixture credentials have already been consumed".to_string(),
        );
    }
    let config_expectation = if mode == ValidationMode::Active {
        ConfigExpectation::Registered
    } else {
        ConfigExpectation::Either
    };
    let config_state = verify_config_state(
        &home,
        &sentinel,
        &server_path,
        &db_path,
        &clients,
        config_expectation,
    )?;
    if marker_agent.enabled {
        probe_marker_token(&state, marker_agent_id, marker_name, &marker_capability)?;
    } else if mode == ValidationMode::Active {
        return Err("one-shot fixture capability has already been consumed".to_string());
    }
    for client in &clients {
        let agent = agents
            .iter()
            .find(|agent| agent.id == client.agent_id)
            .ok_or_else(|| format!("{} fixture credential is missing", client.host.label()))?;
        let registered = config_state
            .registration
            .iter()
            .find(|(host, _)| *host == client.host)
            .map(|(_, registered)| *registered)
            .ok_or_else(|| format!("{} config state is missing", client.host.label()))?;
        if agent.enabled {
            probe_client_token(&state, client)?;
        } else if registered {
            return Err(format!(
                "{} has a registered config for an already revoked credential",
                client.host.label()
            ));
        }
    }
    if !marker_agent.enabled
        && (agents
            .iter()
            .any(|agent| agent.id != marker_agent_id && agent.enabled)
            || config_state
                .registration
                .iter()
                .any(|(_, registered)| *registered))
    {
        return Err(
            "consumed fixture capability requires every client and config to be disconnected"
                .to_string(),
        );
    }
    directory_locks.push(LockedDirectory::open(&home)?);
    directory_locks.push(LockedDirectory::open(&home.join(".cursor"))?);
    directory_locks.push(LockedDirectory::open(&home.join(".codex"))?);
    fixture_lock.verify()?;
    Ok(ValidatedFixture {
        fixture_path,
        root,
        home,
        db_path,
        sentinel,
        activity_floor,
        marker_agent_id,
        marker_capability,
        clients,
        fixture_lock,
        config_locks: config_state.locks,
        db_lock,
        server_lock,
        harness_lock,
        directory_locks,
    })
}

fn fixture_clients_from_value(
    fixture: &Value,
    home: &Path,
    require_existing_configs: bool,
) -> Result<Vec<FixtureClient>, String> {
    let clients = fixture
        .get("clients")
        .and_then(Value::as_object)
        .ok_or_else(|| "fixture is missing clients".to_string())?;
    exact_keys(clients, &["claude", "cursor", "codex"], "clients")?;
    let mut parsed = Vec::new();
    let mut ids = HashSet::new();
    let mut token_hashes = HashSet::new();
    for host in Host::ALL {
        let value = clients
            .get(host.id())
            .ok_or_else(|| format!("fixture is missing {}", host.id()))?;
        exact_keys(
            object(value, host.id())?,
            &["agentId", "agentName", "token", "configPath"],
            host.id(),
        )?;
        let agent_id = value
            .get("agentId")
            .and_then(Value::as_i64)
            .filter(|id| *id > 0)
            .ok_or_else(|| format!("{} agentId is invalid", host.id()))?;
        if !ids.insert(agent_id) {
            return Err("fixture contains duplicate agent ids".to_string());
        }
        let agent_name = strict_text(value, "agentName", 80)?.to_string();
        if agent_name != host.label() {
            return Err(format!("{} agent name is not exact", host.id()));
        }
        let token = WipedOnDrop::new(strict_secret(value, "token")?.to_string());
        if !token_hashes.insert(blake3::hash(token.as_bytes())) {
            return Err("fixture contains duplicate credentials".to_string());
        }
        let config_path = PathBuf::from(strict_text(value, "configPath", 32767)?);
        let expected = hangar_appconfig::host_config_path(host, home);
        if require_existing_configs {
            ensure_same_existing_path(&config_path, &expected, &format!("{} config", host.id()))?;
        } else if !path_eq_case_insensitive(&config_path, &expected) {
            return Err(format!("{} config path is not exact", host.id()));
        }
        parsed.push(FixtureClient {
            host,
            agent_id,
            agent_name,
            token,
            config_path,
        });
    }
    Ok(parsed)
}

fn fixture_server_spec(server: &Path, db_path: &Path, token: &str) -> ServerSpec {
    ServerSpec {
        command: server.to_string_lossy().to_string(),
        args: Vec::new(),
        env: vec![
            ("CODEHANGAR_MCP_TOKEN".to_string(), token.to_string()),
            (
                "CODEHANGAR_DB_PATH".to_string(),
                db_path.to_string_lossy().to_string(),
            ),
        ],
        startup_timeout_sec: 20,
    }
}

fn verify_config_state(
    home: &Path,
    sentinel: &str,
    server: &Path,
    db_path: &Path,
    clients: &[FixtureClient],
    expectation: ConfigExpectation,
) -> Result<VerifiedConfigState, String> {
    if clients.len() != Host::ALL.len() {
        return Err("config validation requires exactly three clients".to_string());
    }
    let mut locks = Vec::new();
    let mut registration = Vec::new();
    for client in clients {
        let status = hangar_appconfig::status(client.host, home);
        if !status.readable {
            return Err(format!("{} config is unreadable", client.host.label()));
        }
        match expectation {
            ConfigExpectation::Registered if !status.registered => {
                return Err(format!("{} registration is absent", client.host.label()))
            }
            _ => {}
        }
        let lock = if status.registered {
            verify_registered_config_file(sentinel, server, db_path, client)?
        } else {
            verify_unregistered_config_file(sentinel, client.host, &client.config_path)?
        };
        registration.push((client.host, status.registered));
        locks.push(lock);
    }
    Ok(VerifiedConfigState {
        locks,
        registration,
    })
}

fn verify_registered_config_file(
    sentinel: &str,
    server: &Path,
    db_path: &Path,
    client: &FixtureClient,
) -> Result<LockedFile, String> {
    let server_text = server.to_string_lossy();
    let db_text = db_path.to_string_lossy();
    let mut lock = LockedFile::open(&client.config_path, false, false)?;
    match client.host {
        Host::Claude | Host::Cursor => {
            let value = WipedJson(read_canonical_json(&mut lock, MAX_CONFIG_BYTES)?);
            let root = object(&value, &format!("{} config", client.host.label()))?;
            exact_keys(
                root,
                &["codehangarAcceptanceSentinel", "unrelated", "mcpServers"],
                &format!("{} config", client.host.label()),
            )?;
            let unrelated = value
                .get("unrelated")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{} unrelated value is invalid", client.host.label()))?;
            exact_keys(
                unrelated,
                &["keep", "count"],
                &format!("{} unrelated value", client.host.label()),
            )?;
            let expected_count = if client.host == Host::Claude { 17 } else { 23 };
            if value
                .get("codehangarAcceptanceSentinel")
                .and_then(Value::as_str)
                != Some(sentinel)
                || unrelated.get("keep").and_then(Value::as_bool) != Some(true)
                || unrelated.get("count").and_then(Value::as_i64) != Some(expected_count)
            {
                return Err(format!("{} sentinel content changed", client.host.label()));
            }
            let servers = value
                .get("mcpServers")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{} mcpServers is invalid", client.host.label()))?;
            if client.host == Host::Claude {
                exact_keys(
                    servers,
                    &["sentinel-existing", "code-hangar"],
                    "Claude mcpServers",
                )?;
                verify_json_sentinel_entry(
                    servers
                        .get("sentinel-existing")
                        .ok_or_else(|| "Claude sentinel MCP entry is absent".to_string())?,
                )?;
            } else {
                exact_keys(servers, &["code-hangar"], "Cursor mcpServers")?;
            }
            let entry = servers
                .get("code-hangar")
                .ok_or_else(|| format!("{} code-hangar entry is absent", client.host.label()))?;
            verify_json_server_entry(entry, client, &server_text, &db_text)?;
        }
        Host::Codex => {
            let bytes = lock.read_bounded(MAX_CONFIG_BYTES)?;
            let text = std::str::from_utf8(&bytes).map_err(to_message)?;
            let doc = text.parse::<DocumentMut>().map_err(to_message)?;
            let root_keys: BTreeSet<&str> = doc.iter().map(|(key, _)| key).collect();
            let expected_root_keys: BTreeSet<&str> = [
                "codehangar_acceptance_sentinel",
                "unrelated_number",
                "mcp_servers",
            ]
            .into_iter()
            .collect();
            if doc
                .get("codehangar_acceptance_sentinel")
                .and_then(Item::as_str)
                != Some(sentinel)
                || doc.get("unrelated_number").and_then(Item::as_integer) != Some(29)
                || root_keys != expected_root_keys
            {
                return Err("ChatGPT sentinel content changed".to_string());
            }
            let servers = doc
                .get("mcp_servers")
                .and_then(Item::as_table)
                .ok_or_else(|| "ChatGPT mcp_servers table is absent".to_string())?;
            let server_keys: BTreeSet<&str> = servers.iter().map(|(key, _)| key).collect();
            let expected_server_keys: BTreeSet<&str> =
                ["sentinel-existing", "code-hangar"].into_iter().collect();
            if server_keys != expected_server_keys {
                return Err("ChatGPT MCP server set changed".to_string());
            }
            verify_toml_sentinel_entry(
                servers
                    .get("sentinel-existing")
                    .ok_or_else(|| "ChatGPT sentinel MCP entry is absent".to_string())?,
            )?;
            let entry = servers
                .get("code-hangar")
                .and_then(Item::as_table)
                .ok_or_else(|| "ChatGPT code-hangar entry is absent".to_string())?;
            let keys: BTreeSet<&str> = entry.iter().map(|(key, _)| key).collect();
            let expected_keys: BTreeSet<&str> = ["args", "command", "env", "startup_timeout_sec"]
                .into_iter()
                .collect();
            if keys != expected_keys
                || entry.get("command").and_then(Item::as_str) != Some(server_text.as_ref())
                || entry.get("startup_timeout_sec").and_then(Item::as_integer) != Some(20)
                || !entry
                    .get("args")
                    .and_then(Item::as_array)
                    .is_some_and(|array| array.is_empty())
            {
                return Err("ChatGPT code-hangar launch spec changed".to_string());
            }
            let env = entry
                .get("env")
                .and_then(Item::as_table)
                .ok_or_else(|| "ChatGPT code-hangar env is invalid".to_string())?;
            let env_keys: BTreeSet<&str> = env.iter().map(|(key, _)| key).collect();
            let expected_env: BTreeSet<&str> = ["CODEHANGAR_DB_PATH", "CODEHANGAR_MCP_TOKEN"]
                .into_iter()
                .collect();
            if env_keys != expected_env
                || env.get("CODEHANGAR_MCP_TOKEN").and_then(Item::as_str)
                    != Some(client.token.as_str())
                || env.get("CODEHANGAR_DB_PATH").and_then(Item::as_str) != Some(db_text.as_ref())
            {
                return Err("ChatGPT code-hangar environment changed".to_string());
            }
        }
    }
    lock.verify()?;
    Ok(lock)
}

fn verify_json_server_entry(
    entry: &Value,
    client: &FixtureClient,
    server: &str,
    db_path: &str,
) -> Result<(), String> {
    let object = object(entry, "JSON server entry")?;
    exact_keys(object, &["command", "args", "env"], "JSON server entry")?;
    if entry.get("command").and_then(Value::as_str) != Some(server)
        || !entry
            .get("args")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        return Err(format!("{} MCP launch spec changed", client.host.label()));
    }
    let env = entry
        .get("env")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{} MCP env is invalid", client.host.label()))?;
    exact_keys(
        env,
        &["CODEHANGAR_MCP_TOKEN", "CODEHANGAR_DB_PATH"],
        "JSON MCP env",
    )?;
    if env.get("CODEHANGAR_MCP_TOKEN").and_then(Value::as_str) != Some(client.token.as_str())
        || env.get("CODEHANGAR_DB_PATH").and_then(Value::as_str) != Some(db_path)
    {
        return Err(format!("{} MCP environment changed", client.host.label()));
    }
    Ok(())
}

fn verify_json_sentinel_entry(entry: &Value) -> Result<(), String> {
    let entry = object(entry, "JSON sentinel MCP entry")?;
    exact_keys(entry, &["command", "args"], "JSON sentinel MCP entry")?;
    let args = entry
        .get("args")
        .and_then(Value::as_array)
        .ok_or_else(|| "JSON sentinel MCP args are invalid".to_string())?;
    if entry.get("command").and_then(Value::as_str) != Some(r"C:\Windows\System32\where.exe")
        || args.len() != 1
        || args[0].as_str() != Some("codehangar-sentinel-never-run")
    {
        return Err("JSON sentinel MCP entry changed".to_string());
    }
    Ok(())
}

fn verify_toml_sentinel_entry(entry: &Item) -> Result<(), String> {
    let entry = entry
        .as_table()
        .ok_or_else(|| "ChatGPT sentinel MCP entry is invalid".to_string())?;
    let keys: BTreeSet<&str> = entry.iter().map(|(key, _)| key).collect();
    let expected: BTreeSet<&str> = ["command", "args", "enabled"].into_iter().collect();
    let args = entry
        .get("args")
        .and_then(Item::as_array)
        .ok_or_else(|| "ChatGPT sentinel MCP args are invalid".to_string())?;
    if keys != expected
        || entry.get("command").and_then(Item::as_str) != Some(r"C:\Windows\System32\where.exe")
        || args.len() != 1
        || args.get(0).and_then(|value| value.as_str()) != Some("codehangar-sentinel-never-run")
        || entry.get("enabled").and_then(Item::as_bool) != Some(false)
    {
        return Err("ChatGPT sentinel MCP entry changed".to_string());
    }
    Ok(())
}

fn baseline_config_bytes(host: Host, sentinel: &str) -> Result<Vec<u8>, String> {
    match host {
        Host::Claude | Host::Cursor => {
            let count = if host == Host::Claude { 17 } else { 23 };
            let servers = if host == Host::Claude {
                json!({
                    "sentinel-existing": {
                        "command": r"C:\Windows\System32\where.exe",
                        "args": ["codehangar-sentinel-never-run"]
                    }
                })
            } else {
                json!({})
            };
            let value = json!({
                "codehangarAcceptanceSentinel": sentinel,
                "unrelated": { "keep": true, "count": count },
                "mcpServers": servers,
            });
            let mut bytes = serde_json::to_vec_pretty(&value).map_err(to_message)?;
            bytes.push(b'\n');
            Ok(bytes)
        }
        Host::Codex => Ok(format!(
            "# {sentinel}\ncodehangar_acceptance_sentinel = \"{sentinel}\"\nunrelated_number = 29\n\n[mcp_servers.sentinel-existing]\ncommand = \"C:\\\\Windows\\\\System32\\\\where.exe\"\nargs = [\"codehangar-sentinel-never-run\"]\nenabled = false\n"
        )
        .into_bytes()),
    }
}

fn verify_unregistered_config_file(
    sentinel: &str,
    host: Host,
    path: &Path,
) -> Result<LockedFile, String> {
    let expected = baseline_config_bytes(host, sentinel)?;
    let mut lock = LockedFile::open(path, false, false)?;
    let actual = lock.read_bounded(MAX_CONFIG_BYTES)?;
    if actual != expected {
        return Err(format!(
            "{} config was not restored byte-for-byte",
            host.label()
        ));
    }
    lock.verify()?;
    Ok(lock)
}

fn verify_config_state_unregistered(home: &Path, sentinel: &str) -> Result<(), String> {
    for host in Host::ALL {
        let status = hangar_appconfig::status(host, home);
        if !status.readable || status.registered {
            return Err(format!("{} config was not restored", host.label()));
        }
        let path = hangar_appconfig::host_config_path(host, home);
        let _lock = verify_unregistered_config_file(sentinel, host, &path)?;
    }
    let claude = read_canonical_json_path(&home.join(".claude.json"), MAX_CONFIG_BYTES)?;
    let cursor =
        read_canonical_json_path(&home.join(".cursor").join("mcp.json"), MAX_CONFIG_BYTES)?;
    for (label, value, count) in [("Claude", claude, 17), ("Cursor", cursor, 23)] {
        exact_keys(
            object(&value, &format!("{label} config"))?,
            &["codehangarAcceptanceSentinel", "unrelated", "mcpServers"],
            &format!("{label} config"),
        )?;
        let unrelated = value
            .get("unrelated")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{label} unrelated value is invalid"))?;
        exact_keys(
            unrelated,
            &["keep", "count"],
            &format!("{label} unrelated value"),
        )?;
        let servers = value
            .get("mcpServers")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{label} mcpServers is invalid"))?;
        if value
            .get("codehangarAcceptanceSentinel")
            .and_then(Value::as_str)
            != Some(sentinel)
            || unrelated.get("keep").and_then(Value::as_bool) != Some(true)
            || unrelated.get("count").and_then(Value::as_i64) != Some(count)
        {
            return Err(format!("{label} sentinel content changed"));
        }
        if label == "Claude" {
            exact_keys(servers, &["sentinel-existing"], "Claude mcpServers")?;
            verify_json_sentinel_entry(
                servers
                    .get("sentinel-existing")
                    .ok_or_else(|| "Claude sentinel MCP entry is absent".to_string())?,
            )?;
        } else {
            exact_keys(servers, &[], "Cursor mcpServers")?;
        }
    }
    let mut codex = LockedFile::open(&home.join(".codex").join("config.toml"), false, false)?;
    let bytes = codex.read_bounded(MAX_CONFIG_BYTES)?;
    let text = std::str::from_utf8(&bytes).map_err(to_message)?;
    let doc = text.parse::<DocumentMut>().map_err(to_message)?;
    let root_keys: BTreeSet<&str> = doc.iter().map(|(key, _)| key).collect();
    let expected_root_keys: BTreeSet<&str> = [
        "codehangar_acceptance_sentinel",
        "unrelated_number",
        "mcp_servers",
    ]
    .into_iter()
    .collect();
    let servers = doc
        .get("mcp_servers")
        .and_then(Item::as_table)
        .ok_or_else(|| "ChatGPT mcp_servers table is absent".to_string())?;
    let server_keys: BTreeSet<&str> = servers.iter().map(|(key, _)| key).collect();
    let expected_server_keys: BTreeSet<&str> = ["sentinel-existing"].into_iter().collect();
    if !text.contains(&format!("# {sentinel}"))
        || doc
            .get("codehangar_acceptance_sentinel")
            .and_then(Item::as_str)
            != Some(sentinel)
        || doc.get("unrelated_number").and_then(Item::as_integer) != Some(29)
        || root_keys != expected_root_keys
        || server_keys != expected_server_keys
    {
        return Err("ChatGPT sentinel content changed".to_string());
    }
    verify_toml_sentinel_entry(
        servers
            .get("sentinel-existing")
            .ok_or_else(|| "ChatGPT sentinel MCP entry is absent".to_string())?,
    )?;
    codex.verify()?;
    Ok(())
}

fn seed_sentinel_configs(home: &Path, sentinel: &str) -> Result<(), String> {
    write_bytes_create_new(
        &home.join(".claude.json"),
        &baseline_config_bytes(Host::Claude, sentinel)?,
    )?;
    write_bytes_create_new(
        &home.join(".cursor").join("mcp.json"),
        &baseline_config_bytes(Host::Cursor, sentinel)?,
    )?;
    write_bytes_create_new(
        &home.join(".codex").join("config.toml"),
        &baseline_config_bytes(Host::Codex, sentinel)?,
    )?;
    Ok(())
}

fn write_json_create_new(path: &Path, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(to_message)?;
    text.push('\n');
    write_bytes_create_new(path, text.as_bytes())
}

fn write_bytes_create_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_FIXTURE_BYTES as usize {
        return Err(format!(
            "refusing invalid output size for {}",
            path.display()
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent", path.display()))?;
    let directories = pin_fixed_local_directory_chain(parent)?;
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!(
            "refusing to overwrite existing output: {}",
            path.display()
        ));
    }
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(OPEN_NO_RECALL);
    let mut file = options
        .open(path)
        .map_err(|error| format!("could not CreateNew {}: {error}", path.display()))?;
    let result = (|| -> Result<(), String> {
        let (identity, is_directory, blocked, links, _) = handle_characteristics(&file)?;
        if is_directory || blocked || links != 1 {
            return Err(format!(
                "new output is not one plain single-link file: {}",
                path.display()
            ));
        }
        file.write_all(bytes).map_err(to_message)?;
        file.sync_all().map_err(to_message)?;
        let (after_identity, after_directory, after_blocked, after_links, after_length) =
            handle_characteristics(&file)?;
        if after_identity != identity
            || after_directory
            || after_blocked
            || after_links != 1
            || after_length != bytes.len() as u64
        {
            return Err(format!(
                "new output changed while writing: {}",
                path.display()
            ));
        }
        for directory in &directories {
            directory.verify()?;
        }
        Ok(())
    })();
    if let Err(primary) = result {
        return match discard_created_file(path, file) {
            Ok(()) => Err(primary),
            Err(cleanup) => Err(format!(
                "{primary}; failed to remove the partial CreateNew output: {cleanup}"
            )),
        };
    }
    Ok(())
}

fn discard_created_file(path: &Path, mut file: File) -> Result<(), String> {
    let mut errors = Vec::new();
    let length = handle_characteristics(&file)
        .map(|value| value.4)
        .unwrap_or(0);
    if let Err(error) = file.seek(SeekFrom::Start(0)) {
        errors.push(format!("seek: {error}"));
    }
    let mut remaining = length;
    let zeroes = [0_u8; 8192];
    while remaining > 0 {
        let count = usize::try_from(remaining.min(zeroes.len() as u64)).unwrap_or(zeroes.len());
        if let Err(error) = file.write_all(&zeroes[..count]) {
            errors.push(format!("wipe: {error}"));
            break;
        }
        remaining -= count as u64;
    }
    if let Err(error) = file.sync_all() {
        errors.push(format!("wipe sync: {error}"));
    }
    if let Err(error) = file.set_len(0) {
        errors.push(format!("truncate: {error}"));
    }
    if let Err(error) = file.sync_all() {
        errors.push(format!("truncate sync: {error}"));
    }
    drop(file);
    if let Err(error) = fs::remove_file(path) {
        errors.push(format!("remove {}: {error}", path.display()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

fn wipe_and_remove_secret_file(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent", path.display()))?;
    let directories = pin_fixed_local_directory_chain(parent)?;
    let mut locked = LockedFile::open(path, true, false)?;
    locked.verify()?;
    let mut errors = Vec::new();
    let length = locked.length;
    if let Err(error) = locked.file.seek(SeekFrom::Start(0)) {
        errors.push(format!("seek: {error}"));
    }
    let mut remaining = length;
    let zeroes = [0_u8; 8192];
    while remaining > 0 {
        let count = usize::try_from(remaining.min(zeroes.len() as u64)).unwrap_or(zeroes.len());
        if let Err(error) = locked.file.write_all(&zeroes[..count]) {
            errors.push(format!("wipe: {error}"));
            break;
        }
        remaining -= count as u64;
    }
    if let Err(error) = locked.file.sync_all() {
        errors.push(format!("wipe sync: {error}"));
    }
    if let Err(error) = locked.file.set_len(0) {
        errors.push(format!("truncate: {error}"));
    }
    if let Err(error) = locked.file.sync_all() {
        errors.push(format!("truncate sync: {error}"));
    }
    match handle_characteristics(&locked.file) {
        Ok((identity, is_directory, blocked, links, final_length))
            if identity == locked.identity
                && !is_directory
                && !blocked
                && links == 1
                && final_length == 0 => {}
        Ok(_) => errors.push(format!(
            "secret file identity changed while it was wiped: {}",
            path.display()
        )),
        Err(error) => errors.push(format!("post-wipe identity: {error}")),
    }
    for directory in &directories {
        if let Err(error) = directory.verify() {
            errors.push(error);
        }
    }
    drop(locked);
    if let Err(error) = fs::remove_file(path) {
        errors.push(format!("remove {}: {error}", path.display()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

#[cfg(test)]
fn read_plain_json(path: &Path, maximum: u64) -> Result<Value, String> {
    let mut file = LockedFile::open(path, false, false)?;
    let bytes = file.read_bounded(maximum)?;
    serde_json::from_slice(&bytes).map_err(to_message)
}

fn read_canonical_json_path(path: &Path, maximum: u64) -> Result<Value, String> {
    let mut file = LockedFile::open(path, false, false)?;
    read_canonical_json(&mut file, maximum)
}

fn read_canonical_json(file: &mut LockedFile, maximum: u64) -> Result<Value, String> {
    let bytes = WipedOnDrop::new(file.read_bounded(maximum)?);
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) || bytes.contains(&0) {
        return Err("JSON must be canonical UTF-8 without BOM or NUL".to_string());
    }
    let value: Value = serde_json::from_slice(bytes.as_slice()).map_err(to_message)?;
    let mut canonical = serde_json::to_vec_pretty(&value).map_err(to_message)?;
    canonical.push(b'\n');
    if bytes.as_slice() != canonical.as_slice() {
        return Err("JSON is not canonical or contains duplicate/ambiguous input".to_string());
    }
    Ok(value)
}

fn fixture_binding(input: FixtureBindingInput<'_>) -> Result<String, String> {
    let material = format!(
        "schema=codehangar/mcp-acceptance-binding/2\nroot={}\ndb={}\nserver={}\nharness={}\nserver_blake3={}\nharness_blake3={}\nsentinel={}\nproject_id={}\nproject_name={}\nactivity_floor={}\nclients_blake3={}\nnonce={}\n",
        canonical_path_key(input.root)?,
        canonical_path_key(input.db_path)?,
        canonical_path_key(input.server)?,
        canonical_path_key(input.harness)?,
        input.server_hash,
        input.harness_hash,
        input.sentinel,
        input.project_id,
        input.project_name,
        input.activity_floor,
        input.clients_blake3,
        input.nonce
    );
    Ok(blake3::hash(material.as_bytes()).to_hex().to_string())
}

fn fixture_clients_blake3(clients: &[FixtureClient]) -> Result<String, String> {
    if clients.len() != Host::ALL.len() {
        return Err("fixture client digest requires exactly three clients".to_string());
    }
    let mut material = String::from("schema=codehangar/mcp-acceptance-clients/1\n");
    for host in Host::ALL {
        let client = clients
            .iter()
            .find(|client| client.host == host)
            .ok_or_else(|| format!("fixture client digest is missing {}", host.id()))?;
        let token_blake3 = blake3::hash(client.token.as_bytes()).to_hex();
        material.push_str(&format!(
            "host={}\nagent_id={}\nagent_name={}\ntoken_blake3={}\nconfig={}\n",
            host.id(),
            client.agent_id,
            client.agent_name,
            token_blake3,
            canonical_path_key(&client.config_path)?,
        ));
    }
    Ok(blake3::hash(material.as_bytes()).to_hex().to_string())
}

fn max_activity_id(state: &AppState) -> Result<i64, String> {
    Ok(hangar_api::automation_activity(state, Some(1000))?
        .into_iter()
        .map(|entry| entry.id)
        .max()
        .unwrap_or(0))
}

fn probe_marker_token(
    state: &AppState,
    marker_agent_id: i64,
    marker_name: &str,
    marker_capability: &str,
) -> Result<(), String> {
    let activity_before = max_activity_id(state)?;
    let response = hangar_api::dispatch_agent_request(
        state,
        AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "acceptance-capability-probe".to_string(),
            token: Some(marker_capability.to_string()),
            method: AgentMethod::ListCatalog,
            params: json!({}),
        },
    );
    if !response.ok {
        return Err("fixture capability does not authenticate against this catalog".to_string());
    }
    if !hangar_api::automation_activity(state, Some(1000))?
        .iter()
        .any(|entry| {
            entry.id > activity_before
                && entry.agent_id == Some(marker_agent_id)
                && entry.agent_name.as_deref() == Some(marker_name)
                && entry.method == "list_catalog"
                && entry.status == "allowed"
        })
    {
        return Err(
            "fixture capability was not authenticated as the sealed marker agent".to_string(),
        );
    }
    Ok(())
}

fn probe_client_token(state: &AppState, client: &FixtureClient) -> Result<(), String> {
    let activity_before = max_activity_id(state)?;
    let response = hangar_api::dispatch_agent_request(
        state,
        AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: format!("acceptance-client-probe-{}", client.host.id()),
            token: Some(client.token.as_str().to_string()),
            method: AgentMethod::CommentsList,
            params: json!({}),
        },
    );
    if response.ok {
        return Err(format!(
            "{} fixture credential unexpectedly has comment-read access",
            client.host.label()
        ));
    }
    if !hangar_api::automation_activity(state, Some(1000))?
        .iter()
        .any(|entry| {
            entry.id > activity_before
                && entry.agent_id == Some(client.agent_id)
                && entry.agent_name.as_deref() == Some(client.agent_name.as_str())
                && entry.method == "comments_list"
                && entry.status == "denied"
        })
    {
        return Err(format!(
            "{} token did not authenticate as its sealed agent id",
            client.host.label()
        ));
    }
    Ok(())
}

fn canonical_path_key(path: &Path) -> Result<String, String> {
    fs::canonicalize(path).map_err(to_message).map(|path| {
        path.to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    })
}

fn normalize_absent_root(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("fixture root must be an absolute path on a drive".to_string());
    }
    let absolute = absolute(path)?;
    if absolute
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return Err("fixture root must not contain dot path components".to_string());
    }
    let leaf = absolute
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "fixture root leaf must be valid Unicode".to_string())?;
    if leaf.ends_with('.') || leaf.ends_with(' ') || leaf.contains(':') {
        return Err("fixture root leaf is not a stable Windows path name".to_string());
    }
    if absolute.file_name().is_none()
        || matches!(
            absolute.components().next(),
            Some(Component::Prefix(prefix))
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    {
        return Err("fixture root must be an absolute path on a drive".to_string());
    }
    let parent = absolute
        .parent()
        .ok_or_else(|| "fixture root has no parent".to_string())?;
    if !parent.is_absolute() || !parent.exists() {
        return Err("fixture root parent must already exist".to_string());
    }
    ensure_fixed_local(parent)?;
    drop(pin_fixed_local_directory_chain(parent)?);
    Ok(absolute)
}

fn create_new_plain_directory(path: &Path, locks: &mut Vec<LockedDirectory>) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!("directory must be absent: {}", path.display()));
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent", path.display()))?;
    for lock in locks.iter() {
        lock.verify()?;
    }
    require_plain_path_entry(parent, true)?;
    fs::create_dir(path).map_err(to_message)?;
    locks.push(LockedDirectory::open(path)?);
    Ok(())
}

fn pin_fixed_local_directory_chain(path: &Path) -> Result<Vec<LockedDirectory>, String> {
    ensure_fixed_local(path)?;
    let mut ancestors: Vec<PathBuf> = path
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .collect();
    ancestors.reverse();
    let mut locks = Vec::new();
    for ancestor in ancestors {
        require_plain_path_entry(&ancestor, true)?;
        locks.push(LockedDirectory::open(&ancestor)?);
    }
    Ok(locks)
}

fn ensure_fixed_local(path: &Path) -> Result<(), String> {
    let absolute = absolute(path)?;
    let wide: Vec<u16> = absolute
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut volume = vec![0_u16; 32768];
    if unsafe { GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) } == 0 {
        return Err(format!(
            "Windows could not bind {} to a volume",
            absolute.display()
        ));
    }
    if unsafe { GetDriveTypeW(volume.as_ptr()) } != DRIVE_FIXED_LOCAL {
        return Err(format!(
            "{} is not on a fixed local volume",
            absolute.display()
        ));
    }
    Ok(())
}

fn require_plain_path_entry(path: &Path, directory: bool) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    let attributes = metadata.file_attributes();
    let blocked = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    if attributes & blocked != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(format!(
            "{} is not a plain local filesystem entry",
            path.display()
        ));
    }
    Ok(())
}

fn handle_characteristics(file: &File) -> Result<(FileIdentity, bool, bool, u32, u64), String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let attributes = info.dwFileAttributes;
    let blocked = attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0;
    Ok((
        FileIdentity {
            volume: info.dwVolumeSerialNumber,
            file: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        },
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        blocked,
        info.nNumberOfLinks,
        ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64,
    ))
}

fn ensure_same_existing_path(actual: &Path, expected: &Path, label: &str) -> Result<(), String> {
    if canonical_path_key(actual)? != canonical_path_key(expected)? {
        return Err(format!(
            "{label} does not match the sealed acceptance fixture"
        ));
    }
    Ok(())
}

fn path_eq_case_insensitive(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&right.to_string_lossy().replace('/', "\\"))
}

fn exact_keys(object: &Map<String, Value>, expected: &[&str], label: &str) -> Result<(), String> {
    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = expected.iter().copied().collect();
    if actual != expected {
        return Err(format!("{label} has unexpected or missing fields"));
    }
    Ok(())
}

fn object<'a>(value: &'a Value, label: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{label} must be a JSON object"))
}

fn strict_text<'a>(value: &'a Value, key: &str, maximum: usize) -> Result<&'a str, String> {
    let text = value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} must be a string"))?;
    if text.is_empty()
        || text.len() > maximum
        || text.chars().any(|character| character.is_control())
    {
        return Err(format!("{key} is invalid"));
    }
    Ok(text)
}

fn strict_secret<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    let text = strict_text(value, key, 4096)?;
    if text.chars().any(char::is_whitespace) {
        return Err(format!("{key} is invalid"));
    }
    Ok(text)
}

fn strict_hex<'a>(value: &'a Value, key: &str, length: usize) -> Result<&'a str, String> {
    let text = strict_text(value, key, length)?;
    if text.len() != length
        || !text
            .chars()
            .all(|character| character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
    {
        return Err(format!(
            "{key} must be {length} lowercase hexadecimal characters"
        ));
    }
    Ok(text)
}

fn fixture_string<'a>(fixture: &'a Value, key: &str) -> Result<&'a str, String> {
    fixture
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("fixture is missing {key}"))
}

fn fixture_path_value(fixture: &Value, key: &str) -> Result<PathBuf, String> {
    Ok(PathBuf::from(fixture_string(fixture, key)?))
}

fn wait_for_ready(state: &AppState) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = hangar_api::startup_status(state);
        match status.state.as_str() {
            "ready" => return Ok(()),
            "failed" => return Err(format!("inventory failed to open: {}", status.message)),
            _ if Instant::now() >= deadline => {
                return Err("inventory did not become ready within 30 seconds".to_string())
            }
            _ => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn host_from_id(id: &str) -> Result<Host, String> {
    Host::from_id(id).ok_or_else(|| format!("unknown fixture host: {id}"))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        env::current_dir()
            .map_err(to_message)
            .map(|cwd| cwd.join(path))
    }
}

fn to_message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn hard_linked_fixture_input_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("fixture.json");
        let alias = temp.path().join("alias.json");
        fs::write(&original, b"{}\n").unwrap();
        fs::hard_link(&original, &alias).unwrap();
        let error = LockedFile::open(&original, false, false)
            .err()
            .expect("hard-linked file must be rejected");
        assert!(error.contains("single-link"), "{error}");
    }

    #[test]
    fn junction_in_fixture_chain_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        let junction = temp.path().join("junction");
        fs::create_dir(&target).unwrap();
        let output = Command::new("cmd.exe")
            .args([
                "/d",
                "/c",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                target.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(pin_fixed_local_directory_chain(&junction).is_err());
    }

    #[test]
    fn canonical_fixture_parser_rejects_duplicate_or_ambiguous_json() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fixture.json");
        fs::write(&path, b"{\"schemaVersion\":4,\"schemaVersion\":4}\n").unwrap();
        let mut file = LockedFile::open(&path, false, false).unwrap();
        assert!(read_canonical_json(&mut file, MAX_FIXTURE_BYTES).is_err());
    }

    #[test]
    fn binding_changes_when_fixture_is_relocated() {
        let temp = tempfile::tempdir().unwrap();
        let one = temp.path().join("one");
        let two = temp.path().join("two");
        fs::create_dir(&one).unwrap();
        fs::create_dir(&two).unwrap();
        for root in [&one, &two] {
            fs::write(root.join("db"), b"db").unwrap();
            fs::write(root.join("server"), b"server").unwrap();
            fs::write(root.join("harness"), b"harness").unwrap();
        }
        let a = fixture_binding(FixtureBindingInput {
            root: &one,
            db_path: &one.join("db"),
            server: &one.join("server"),
            harness: &one.join("harness"),
            server_hash: "a",
            harness_hash: "b",
            sentinel: "sentinel",
            project_id: 1,
            project_name: "Fixture Project",
            activity_floor: 0,
            clients_blake3: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            nonce: "nonce",
        })
        .unwrap();
        let b = fixture_binding(FixtureBindingInput {
            root: &two,
            db_path: &two.join("db"),
            server: &two.join("server"),
            harness: &two.join("harness"),
            server_hash: "a",
            harness_hash: "b",
            sentinel: "sentinel",
            project_id: 1,
            project_name: "Fixture Project",
            activity_floor: 0,
            clients_blake3: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            nonce: "nonce",
        })
        .unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn binding_pins_project_activity_floor_and_client_digest() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("fixture");
        fs::create_dir(&root).unwrap();
        for name in ["db", "server", "harness"] {
            fs::write(root.join(name), name.as_bytes()).unwrap();
        }
        let bind = |project_name: &str, activity_floor: i64, clients_blake3: &str| {
            fixture_binding(FixtureBindingInput {
                root: &root,
                db_path: &root.join("db"),
                server: &root.join("server"),
                harness: &root.join("harness"),
                server_hash: "server-hash",
                harness_hash: "harness-hash",
                sentinel: "sentinel",
                project_id: 1,
                project_name,
                activity_floor,
                clients_blake3,
                nonce: "nonce",
            })
            .unwrap()
        };
        let base = bind(
            "Fixture Project",
            7,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        );
        assert_ne!(
            base,
            bind(
                "Forged Project",
                7,
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            )
        );
        assert_ne!(
            base,
            bind(
                "Fixture Project",
                8,
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            )
        );
        assert_ne!(
            base,
            bind(
                "Fixture Project",
                7,
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
            )
        );
    }

    #[test]
    fn client_token_probe_rejects_token_to_agent_id_confusion() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::open(&temp.path().join("codehangar.sqlite3")).unwrap();
        wait_for_ready(&state).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let project_id = hangar_api::projects_list(&state).unwrap()[0].id;
        let claude = hangar_api::automation_register(
            &state,
            "Claude".to_string(),
            vec!["read_structure".to_string()],
            vec![project_id],
        )
        .unwrap();
        let cursor = hangar_api::automation_register(
            &state,
            "Cursor".to_string(),
            vec!["read_structure".to_string()],
            vec![project_id],
        )
        .unwrap();
        let confused = FixtureClient {
            host: Host::Claude,
            agent_id: claude.agent.id,
            agent_name: claude.agent.name,
            token: WipedOnDrop::new(cursor.token),
            config_path: temp.path().join("unused-config"),
        };
        let error = probe_client_token(&state, &confused)
            .expect_err("a token for another agent id must be rejected");
        assert!(error.contains("sealed agent id"), "{error}");
    }

    #[test]
    fn partial_client_revoke_disconnect_is_resumable() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("partial-disconnect");
        let server = temp.path().join(hangar_appconfig::SERVER_EXE_NAME);
        fs::write(&server, b"fixture").unwrap();
        prepare_inner(&root, &server, None).unwrap();
        let fixture = root.join(FIXTURE_FILE);
        let error = disconnect_inner(&fixture, Some(1), false)
            .expect_err("the injected partial disconnect must fail");
        assert!(error.contains("partial disconnect"), "{error}");
        assert!(fixture.exists());

        disconnect_inner(&fixture, None, false).unwrap();
        assert!(!fixture.exists());
        assert!(root.join("mcp-disconnect.json").exists());
        let claude =
            read_plain_json(&root.join("home").join(".claude.json"), MAX_CONFIG_BYTES).unwrap();
        let sentinel = claude["codehangarAcceptanceSentinel"].as_str().unwrap();
        verify_config_state_unregistered(&root.join("home"), sentinel).unwrap();
        let state = AppState::open(&root.join("codehangar.sqlite3")).unwrap();
        wait_for_ready(&state).unwrap();
        assert!(hangar_api::automation_agents(&state)
            .unwrap()
            .iter()
            .all(|agent| !agent.enabled));
    }

    #[test]
    fn post_marker_revoke_disconnect_is_resumable() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("marker-disconnect");
        let server = temp.path().join(hangar_appconfig::SERVER_EXE_NAME);
        fs::write(&server, b"fixture").unwrap();
        prepare_inner(&root, &server, None).unwrap();
        let fixture = root.join(FIXTURE_FILE);
        let error = disconnect_inner(&fixture, None, true)
            .expect_err("the injected post-marker disconnect must fail");
        assert!(error.contains("after marker revoke"), "{error}");
        assert!(fixture.exists());

        disconnect_inner(&fixture, None, false).unwrap();
        assert!(!fixture.exists());
        assert!(root.join("mcp-disconnect.json").exists());
    }

    #[test]
    fn partial_registration_failure_rolls_back_configs_and_all_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("partial-prepare");
        let server = temp.path().join(hangar_appconfig::SERVER_EXE_NAME);
        fs::write(&server, b"fixture").unwrap();
        let error = prepare_inner(&root, &server, Some(1))
            .expect_err("the injected partial prepare must fail");
        assert!(error.contains("all fixture registrations and credentials were rolled back"));
        assert!(!root.join(FIXTURE_FILE).exists());

        let home = root.join("home");
        let claude = read_plain_json(&home.join(".claude.json"), MAX_CONFIG_BYTES).unwrap();
        let sentinel = claude["codehangarAcceptanceSentinel"]
            .as_str()
            .expect("sentinel must remain")
            .to_string();
        verify_config_state_unregistered(&home, &sentinel).unwrap();
        let state = AppState::open(&root.join("codehangar.sqlite3")).unwrap();
        wait_for_ready(&state).unwrap();
        assert!(hangar_api::automation_agents(&state)
            .unwrap()
            .into_iter()
            .all(|agent| !agent.enabled));
    }

    #[test]
    fn post_write_prepare_failure_wipes_fixture_and_rolls_back_all_access() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("post-write-prepare");
        let server = temp.path().join(hangar_appconfig::SERVER_EXE_NAME);
        fs::write(&server, b"fixture").unwrap();
        let error = prepare_inner(&root, &server, Some(0))
            .expect_err("the injected post-write prepare must fail");
        assert!(error.contains("all fixture registrations and credentials were rolled back"));
        assert!(!root.join(FIXTURE_FILE).exists());

        let home = root.join("home");
        let claude = read_plain_json(&home.join(".claude.json"), MAX_CONFIG_BYTES).unwrap();
        let sentinel = claude["codehangarAcceptanceSentinel"]
            .as_str()
            .expect("sentinel must remain")
            .to_string();
        verify_config_state_unregistered(&home, &sentinel).unwrap();
        let state = AppState::open(&root.join("codehangar.sqlite3")).unwrap();
        wait_for_ready(&state).unwrap();
        assert!(hangar_api::automation_agents(&state)
            .unwrap()
            .into_iter()
            .all(|agent| !agent.enabled));
    }
}
