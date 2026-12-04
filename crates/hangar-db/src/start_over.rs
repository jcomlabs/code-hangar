//! Start over ("Reset all") with the person's choice about Recovery.
//!
//! The whole catalog lives in one SQLCipher file. Starting over deletes that
//! file at the next launch, before any connection opens: that takes the same
//! time whatever the size, and it really gives the disk space back. The person
//! chooses what happens to the Recovery records (the mutation journal):
//!
//! * **erase**: the journal goes with the file, exactly like the original reset;
//! * **keep**: before the request is saved, the journal tables are copied into an
//!   encrypted side file next to the database, with the same key. The next
//!   launch deletes the database, then copies the tables back into the fresh
//!   file in one transaction, before anything else can use it.
//!
//! Files next to the database (`<db>` is its full path):
//!
//! | file | meaning |
//! |---|---|
//! | `<db>.reset-pending.tmp-<random>` | a new, exact request candidate; never reopened by name |
//! | `<db>.reset-pending` | the request: erase, or keep plus the copy's id |
//! | `<db>.recovery-carry.tmp-<random>` | a pinned copy while SQLite writes it |
//! | `<db>.recovery-carry` | the finished, synced copy of the Recovery tables |
//! | `<db>.recovery-carry.armed` | the wipe happened; the copy must be imported |
//!
//! Order of events, and what a stop at each point leaves behind:
//!
//! 1. The copy is written to a random CREATE_NEW staging leaf, checked, synced
//!    and renamed through its exact handle. If the app
//!    stops before step 2, the next launch finds a copy with neither a request
//!    nor an arm marker. The database was never wiped, so it still holds those
//!    records. The unauthenticated copy is ignored and retained for manual
//!    cleanup; its pathname alone grants no cleanup authority.
//! 2. The request is saved through another random CREATE_NEW leaf, read back,
//!    synced and promoted through its exact handle. Only one request can
//!    wait at a time: a second start over is refused until it is finished or
//!    cancelled.
//! 3. Next launch, before the database opens: bind the encrypted catalog and
//!    every present database leaf, open it read-only with its existing key and
//!    require its waiting-request setting to equal the request id. Then check
//!    the copy again (it must
//!    open with the key, pass its check, carry the request's id and hold every
//!    row it lists). A damaged copy erases nothing and withdraws the request;
//!    a copy that can't be read right now leaves the request waiting. Only then
//!    delete the previously bound database files through those handles. The
//!    old process may still hold them for a moment, so this is retried. If it
//!    keeps failing, the request stays and the next launch tries again. The
//!    copy stays current meanwhile, because every file-changing action refuses
//!    to start while a request is waiting ([`start_over_pending`]).
//! 4. Arm: the bound request file is renamed to `.armed` without replacement
//!    (or copied into a CREATE_NEW exact leaf when the rename fails). A request
//!    next to a matching arm marker was already applied, so it never wipes
//!    again. A stop after the wipe but before this durable arm is left for
//!    manual recovery; a later same-name catalog never satisfies the old id.
//! 5. After the fresh database opens, the copy is imported in one transaction.
//!    That transaction also records the copy's id, and is checked inside the
//!    same write lock, so a copy is never imported twice.
//! 6. The copy is deleted, then a request the arm step couldn't remove, then
//!    the arm marker (which stays while that request does).
//!
//! A failed import keeps the copy and the arm marker, lets the app start with
//! the fresh database, and is retried at every launch until it succeeds, or
//! until the person starts over again and chooses erase. While the copy waits
//! ([`recovery_carry_pending`]), every action that writes Recovery records
//! refuses to start, so the fresh journal stays empty: its ids start again at
//! 1 and would clash with the saved rows. The import also refuses to mix the
//! saved rows into a journal table that already has rows.
//!
//! Every request carries an id that is also written into the live database
//! before the request is saved. That is how [`Db::cancel_pending_start_over`]
//! knows the data file it has open is still the one the request was made from,
//! and so still holds everything the request would erase.
//!
//! Erase also removes Code Hangar's own folders next to the data file whose
//! contents only Recovery can use (the caller names them, for example the
//! previous versions of edited files). They are removed only after the data
//! file is gone: each is first renamed to `<name>.erased-<id>` in one step, so
//! a later write can never land in a folder that is being erased, and a copy
//! that can't be deleted yet is deleted at a later launch. When the rename
//! itself fails (a file inside is held open), the folder's contents at that
//! moment are captured in a versioned `<name>.erase-pending` exact-object
//! manifest. Only matching no-follow handles are deleted, now and at later
//! launches; the launch then reports which folders are still on disk instead
//! of a full erase. Renamed `<name>.erased-<id>` folders get the same proof in
//! an adjacent manifest. Missing, legacy, malformed or incomplete proofs never
//! authorize deletion, so those folders remain visible for manual cleanup.

use std::fs;
#[cfg(test)]
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::exact_file::{ExactFile, ExactFileSet};

mod exact_erase;

use exact_erase::{capture_and_write, capture_root_identity, entry_is_pending, ErasePurpose};

#[cfg(test)]
use super::apply_cipher_key;
#[cfg(test)]
use super::wipe_database_files;
use super::{
    configure_file_connection, configure_file_read_connection, database_wipe_paths,
    reset_sentinel_path, Db, DbError, DbResult,
};

const REQUEST_HEADER: &str = "code-hangar-start-over/v2";
const ERASE_LINE: &str = "mode=erase-recovery";
const KEEP_LINE: &str = "mode=keep-recovery";
const CARRY_LINE_PREFIX: &str = "carry=";
const REQUEST_LINE_PREFIX: &str = "request=";
const MAX_REQUEST_BYTES: usize = 1024;
const CARRY_FORMAT: &str = "1";
/// Recorded in the fresh database by the import transaction itself.
pub const RECOVERY_IMPORTED_SETTING: &str = "start_over.recovery_imported";
/// Recorded in the live database just before a request is saved: the request's
/// id. A fresh database never has it, so it proves the open file is the old one.
pub const WAITING_REQUEST_SETTING: &str = "start_over.waiting_request";
/// Folders erased with Recovery are renamed `<name>` + this + an id first.
const ERASED_FOLDER_MARK: &str = ".erased-";
const ERASED_FOLDER_PROOF_SUFFIX: &str = ".erase-manifest-v2";
const DEFAULT_WIPE_ATTEMPTS: u32 = 40;
const CARRY_BOOKKEEPING_TABLES: [&str; 2] = ["carry_meta", "carry_table"];

/// Refusal for Keep Recovery while an earlier copy is still waiting. The caller
/// has just retried that import and it failed again, so a restart is not the
/// next step: erasing is the only way to start over now.
const CARRY_STILL_PENDING: &str = "Code Hangar still can't bring back Recovery from your last start over, so it didn't start over. Nothing changed. To start over now, choose Erase Recovery too.";

/// Cancel refusals. The request stays exactly as it was in each case.
const CANCEL_UNREADABLE: &str = "Code Hangar didn't cancel the start over because it can't read the waiting request. Nothing changed. Restart Code Hangar, then try again.";
const CANCEL_ALREADY_ERASED: &str = "Code Hangar didn't cancel the start over because its data file was already erased at an earlier launch. Nothing changed. Restart Code Hangar to finish starting over.";
const CANCEL_CANT_CONFIRM: &str = "Code Hangar didn't cancel the start over because it can't confirm the request was made from the data file it has open. Nothing changed. Restart Code Hangar to finish starting over.";

/// Refusal for a second start over while one already waits for the restart.
/// Replacing the waiting request (and its Recovery copy) could leave a request
/// next to a copy made for another one. Fails closed: a request file that
/// can't be checked counts as waiting.
pub const START_OVER_ALREADY_WAITING: &str = "Code Hangar didn't start over again because a start over is already waiting. Nothing changed. Restart Code Hangar to finish it, or press Cancel start over in Settings › Project folders.";

/// Next to a folder erased with Recovery that couldn't be set aside in one
/// step: `<name>` + this is its versioned exact-object cleanup manifest.
const ERASE_PENDING_SUFFIX: &str = ".erase-pending";

/// What starting over does with the Recovery records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartOverMode {
    /// Erase everything, Recovery records included (the original reset).
    EraseRecovery,
    /// Keep the Recovery records: copy them out now, bring them back after the wipe.
    KeepRecovery,
}

/// One table carried across a start over that keeps Recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryTable {
    /// Table name: letters, digits and `_` only.
    pub name: String,
    /// SQL condition over the live database (`main`) choosing the rows to keep.
    /// `None` keeps every row.
    pub filter: Option<String>,
    /// Columns cleared in the copy because they point at catalog rows that the
    /// wipe deletes.
    pub cleared_columns: Vec<String>,
    /// Columns that point at catalog rows but can't be empty: the copy sets
    /// them to 0, an id no catalog row has, and the table's owner links the
    /// row again later (for example by the file path it recorded).
    pub unlinked_columns: Vec<String>,
}

/// A start over waiting for the next launch, as far as the request file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingStartOver {
    /// No start over is waiting.
    None,
    /// A start over is waiting. `None` when the request can't be read.
    Waiting { keep_recovery: Option<bool> },
}

/// What [`Db::cancel_pending_start_over`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartOverCancelOutcome {
    /// No start over was waiting, so nothing was withdrawn.
    NothingWaiting,
    /// The request is withdrawn: the next launch erases nothing. With
    /// `recovery_copy_removed`, the saved copy of Recovery made for it was
    /// deleted too (the data file still holds everything it copied).
    Cancelled {
        kept_recovery: bool,
        recovery_copy_removed: bool,
    },
}

/// What the launch step did before the database opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingResetOutcome {
    /// No start over was waiting.
    NoReset,
    /// The database was deleted, Recovery records included, and so was every
    /// folder erased with it.
    Erased,
    /// The database was deleted, Recovery records included, but these folders
    /// erased with it are still (partly) on disk: a file inside was held open.
    /// `still_on_disk` names folders whose leftovers are listed (or set
    /// aside): what was in them at the wipe is deleted at a later launch, and
    /// anything written there after the wipe is never touched.
    /// `not_retried` holds the full paths of folders whose leftovers couldn't
    /// even be listed: no later launch knows what to delete there, so the
    /// person has to delete them.
    ErasedLeavingFolders {
        still_on_disk: Vec<String>,
        not_retried: Vec<PathBuf>,
    },
    /// The database was deleted and the Recovery copy is ready to import.
    WipedKeepingRecovery,
    /// The database was deleted, but the step that marks the wipe as done
    /// failed, so nothing is imported automatically. The request and Recovery
    /// copy stay for manual recovery; no later catalog is erased for this id.
    WipedRecoveryNotBackYet,
    /// The database could not be deleted (usually another program still has
    /// it open). The request stays and the next launch tries again.
    NotYetApplied,
    /// Keep was chosen, but the Recovery copy (or the key that opens it)
    /// can't be read right now, so nothing was deleted. The request stays and
    /// the next launch tries again.
    CopyNotReadableYet,
    /// Keep was chosen but the Recovery copy is missing, so nothing was deleted.
    SkippedCarryMissing,
    /// Keep was chosen but the Recovery copy failed its check before the wipe
    /// (damaged, or made for a different request), so nothing was deleted.
    SkippedCarryUnusable,
}

/// What importing the Recovery copy did after the fresh database opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarryImportOutcome {
    /// No copy was waiting to be imported.
    NothingPending,
    /// Every table was copied back and the row counts matched.
    Imported { rows: u64 },
    /// This copy had already been imported; only the files were cleaned up.
    AlreadyImported,
    /// Nothing was imported. The copy and its marker stay for the next launch.
    Failed { carry_path: PathBuf, error: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    Erase,
    Keep { carry_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedRequest {
    mode: Request,
    request_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    Present,
    Absent,
    /// The file system would not say (permissions, a locked volume). Treated
    /// as "don't know", never as absent.
    Unknown,
}

enum ImportStep {
    Imported(u64),
    AlreadyImported,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_owned();
    value.push(suffix);
    PathBuf::from(value)
}

/// The encrypted copy of the Recovery tables made by a keep-Recovery start over.
pub fn recovery_carry_path(db_path: &Path) -> PathBuf {
    with_suffix(db_path, ".recovery-carry")
}

/// Present after the wipe while the copy still has to be imported.
pub fn recovery_carry_armed_path(db_path: &Path) -> PathBuf {
    with_suffix(db_path, ".recovery-carry.armed")
}

fn recovery_carry_temp_path(db_path: &Path) -> PathBuf {
    with_suffix(db_path, ".recovery-carry.tmp")
}

fn legacy_request_temp_path(db_path: &Path) -> PathBuf {
    with_suffix(&reset_sentinel_path(db_path), ".tmp")
}

#[cfg(test)]
fn request_temp_path(db_path: &Path) -> PathBuf {
    legacy_request_temp_path(db_path)
}

fn presence(path: &Path) -> Presence {
    match fs::symlink_metadata(path) {
        Ok(_) => Presence::Present,
        Err(error) if error.kind() == ErrorKind::NotFound => Presence::Absent,
        Err(_) => Presence::Unknown,
    }
}

/// True while a start over is waiting for the next launch. Fails closed: when
/// the request file can't be checked, it counts as waiting.
pub fn start_over_pending(db_path: &Path) -> bool {
    presence(&reset_sentinel_path(db_path)) != Presence::Absent
}

/// True while a Recovery copy from an earlier start over still has to be
/// imported. Fails closed like [`start_over_pending`].
pub fn recovery_carry_pending(db_path: &Path) -> bool {
    presence(&recovery_carry_armed_path(db_path)) != Presence::Absent
}

fn valid_request_id(value: &str) -> bool {
    value.len() == super::DB_KEY_BYTES * 2
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Parse only the canonical, versioned request format. Legacy text, duplicate
/// fields, unknown fields, whitespace variants and incoherent mode/carry pairs
/// grant no deletion authority.
fn parse_request(bytes: &[u8]) -> Result<ParsedRequest, ()> {
    if bytes.is_empty() || bytes.len() > MAX_REQUEST_BYTES {
        return Err(());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    if !text.ends_with('\n') || text.contains('\r') {
        return Err(());
    }
    let lines = text[..text.len() - 1].split('\n').collect::<Vec<_>>();
    if lines
        .iter()
        .any(|line| line.is_empty() || line.trim() != *line)
    {
        return Err(());
    }
    let (mode, request_id) = match lines.as_slice() {
        [header, mode, request] if *header == REQUEST_HEADER && *mode == ERASE_LINE => {
            let request_id = request.strip_prefix(REQUEST_LINE_PREFIX).ok_or(())?;
            if !valid_request_id(request_id) {
                return Err(());
            }
            (Request::Erase, request_id.to_string())
        }
        [header, mode, request, carry] if *header == REQUEST_HEADER && *mode == KEEP_LINE => {
            let request_id = request.strip_prefix(REQUEST_LINE_PREFIX).ok_or(())?;
            let carry_id = carry.strip_prefix(CARRY_LINE_PREFIX).ok_or(())?;
            if !valid_request_id(request_id)
                || !valid_request_id(carry_id)
                || carry_id != request_id
            {
                return Err(());
            }
            (
                Request::Keep {
                    carry_id: carry_id.to_string(),
                },
                request_id.to_string(),
            )
        }
        _ => return Err(()),
    };
    Ok(ParsedRequest { mode, request_id })
}

fn read_request(path: &Path) -> Result<Option<ParsedRequest>, ()> {
    match fs::read(path) {
        Ok(bytes) => parse_request(&bytes).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

fn open_request_exact(path: &Path) -> Result<Option<(ParsedRequest, ExactFile)>, ()> {
    open_request_exact_explained(path).map_err(|_| ())
}

/// [`open_request_exact`], saying why the request couldn't be read.
fn open_request_exact_explained(path: &Path) -> Result<Option<(ParsedRequest, ExactFile)>, String> {
    let Some(mut file) = ExactFile::open_guarded(path)
        .map_err(|error| format!("The start over request couldn't be opened: {error}"))?
    else {
        return Ok(None);
    };
    let bytes = file
        .read_all(MAX_REQUEST_BYTES)
        .map_err(|error| format!("The start over request couldn't be read: {error}"))?;
    let request = parse_request(&bytes)
        .map_err(|()| "The start over request isn't in the expected format.".to_string())?;
    Ok(Some((request, file)))
}

fn request_body(request: &Request, request_id: &str) -> String {
    match request {
        Request::Erase => {
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\n{REQUEST_LINE_PREFIX}{request_id}\n")
        }
        Request::Keep { carry_id } => format!(
            "{REQUEST_HEADER}\n{KEEP_LINE}\n{REQUEST_LINE_PREFIX}{request_id}\n{CARRY_LINE_PREFIX}{carry_id}\n"
        ),
    }
}

fn write_request(db_path: &Path, request: &Request, request_id: &str) -> DbResult<()> {
    let target = reset_sentinel_path(db_path);
    let body = request_body(request, request_id);
    let result = (|| -> std::io::Result<()> {
        for _ in 0..8 {
            let temp = with_suffix(&target, &format!(".tmp-{}", secure_token()?));
            let mut file = match ExactFile::create_new(&temp, false) {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            if let Err(error) = file
                .write_all_synced(body.as_bytes())
                .and_then(|()| file.rename_no_replace(&target))
            {
                let _ = file.dispose();
                return Err(error);
            }
            return Ok(());
        }
        Err(std::io::Error::new(
            ErrorKind::AlreadyExists,
            "could not allocate a unique request staging file",
        ))
    })();
    result.map_err(|error| {
        DbError::Message(format!(
            "Code Hangar couldn't save your request to start over. Nothing changed. Details: {error}"
        ))
    })
}

fn remove_carry_file_set(path: &Path) -> DbResult<()> {
    let mut files = ExactFileSet::capture(&carry_file_set_paths(path)).map_err(|error| {
        DbError::FileRead(format!(
            "Failed to acquire exact Recovery-copy handles: {error}"
        ))
    })?;
    files.dispose_remaining().map_err(|error| {
        DbError::FileRead(format!(
            "Failed to remove the exact Recovery-copy object: {error}"
        ))
    })
}

fn carry_file_set_paths(path: &Path) -> Vec<PathBuf> {
    let mut paths = vec![path.to_path_buf()];
    paths.extend(
        ["-journal", "-wal", "-shm"]
            .into_iter()
            .map(|suffix| with_suffix(path, suffix)),
    );
    paths
}

fn secure_token() -> std::io::Result<String> {
    super::generate_key_material()
        .map(|bytes| super::hex_encode(&bytes))
        .map_err(|error| std::io::Error::other(error.to_string()))
}

fn new_request_id() -> DbResult<String> {
    secure_token().map_err(|error| {
        DbError::FileRead(format!(
            "Windows could not generate a start-over request id: {error}"
        ))
    })
}

fn new_carry_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{nanos:x}", std::process::id())
}

fn validate_identifier(name: &str) -> DbResult<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.to_ascii_lowercase().starts_with("sqlite_")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(DbError::InvalidInput(format!(
            "`{name}` is not a table or column name Code Hangar can copy."
        )))
    }
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn table_columns(conn: &Connection, schema: &str, table: &str) -> DbResult<Vec<String>> {
    let mut statement = conn.prepare(&format!(
        "PRAGMA {schema}.table_info({})",
        quote_identifier(table)
    ))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(columns)
}

fn retry(attempts: u32, mut step: impl FnMut() -> DbResult<()>) -> bool {
    let attempts = attempts.max(1);
    for attempt in 0..attempts {
        if step().is_ok() {
            return true;
        }
        if attempt + 1 < attempts {
            sleep(Duration::from_millis(
                (50 * u64::from(attempt + 1)).min(500),
            ));
        }
    }
    false
}

/// Save a start over request for the next launch. Keep first writes and checks
/// the Recovery copy; the request is saved only after the copy is safely on
/// disk, so a request to keep never exists without its copy.
pub(crate) fn schedule(
    db_path: &Path,
    cipher_key: &str,
    mode: StartOverMode,
    recovery_tables: &[CarryTable],
) -> DbResult<()> {
    // Never replace a waiting request. Its live marker, its copy and the
    // request file are written one after another, so replacing them could
    // leave a request next to a copy made for another one: the next launch
    // would wipe, then refuse that copy, and Recovery would be lost.
    if start_over_pending(db_path) {
        return Err(DbError::Message(START_OVER_ALREADY_WAITING.to_string()));
    }
    let request_id = new_request_id()?;
    match mode {
        StartOverMode::EraseRecovery => {
            mark_live_request(db_path, cipher_key, &request_id)?;
            write_request(db_path, &Request::Erase, &request_id)
        }
        StartOverMode::KeepRecovery => {
            // A copy from an earlier start over that was never imported would be
            // replaced by this one. Refuse instead of losing it.
            if recovery_carry_pending(db_path) {
                return Err(DbError::Message(CARRY_STILL_PENDING.to_string()));
            }
            if carry_file_set_paths(&recovery_carry_path(db_path))
                .iter()
                .any(|path| presence(path) != Presence::Absent)
            {
                return Err(DbError::Message(CARRY_STILL_PENDING.to_string()));
            }
            validate_carry_tables(recovery_tables)?;
            mark_live_request(db_path, cipher_key, &request_id)?;
            export_carry(db_path, cipher_key, &request_id, recovery_tables)?;
            write_request(
                db_path,
                &Request::Keep {
                    carry_id: request_id.clone(),
                },
                &request_id,
            )
        }
    }
}

/// Write the request's id into the live database, before the request itself
/// is saved (see [`Db::cancel_pending_start_over`]).
fn mark_live_request(db_path: &Path, cipher_key: &str, request_id: &str) -> DbResult<()> {
    let marked = Connection::open(db_path)
        .map_err(DbError::from)
        .and_then(|conn| {
            configure_file_connection(&conn, cipher_key)?;
            conn.execute(
                "INSERT INTO main.setting(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![WAITING_REQUEST_SETTING, request_id],
            )?;
            Ok(())
        });
    marked.map_err(|error| {
        DbError::Message(format!(
            "Code Hangar couldn't save your request to start over. Nothing changed. Details: {error}"
        ))
    })
}

fn validate_carry_tables(tables: &[CarryTable]) -> DbResult<()> {
    for table in tables {
        validate_identifier(&table.name)?;
        if CARRY_BOOKKEEPING_TABLES.contains(&table.name.as_str()) {
            return Err(DbError::InvalidInput(format!(
                "`{}` is reserved for the Recovery copy's own bookkeeping.",
                table.name
            )));
        }
        for column in table.cleared_columns.iter().chain(&table.unlinked_columns) {
            validate_identifier(column)?;
        }
    }
    Ok(())
}

fn export_carry(
    db_path: &Path,
    cipher_key: &str,
    carry_id: &str,
    tables: &[CarryTable],
) -> DbResult<()> {
    validate_carry_tables(tables)?;
    let carry = recovery_carry_path(db_path);
    let (temp, mut staging) = create_random_carry_staging(db_path)?;
    if let Err(error) = write_carry(db_path, cipher_key, &temp, carry_id, tables) {
        cleanup_carry_staging(&temp, &mut staging);
        return Err(DbError::Message(format!(
            "Code Hangar couldn't save a copy of what Recovery needs, so it didn't start over. Nothing changed. Details: {error}"
        )));
    }
    // The copy is complete and verified. Sync and revalidate the exact
    // CREATE_NEW object, then promote that handle without replacement.
    if let Err(error) = staging
        .sync_all()
        .and_then(|()| staging.refresh())
        .and_then(|()| staging.reacquire_for_delete())
        .and_then(|()| staging.rename_no_replace(&carry))
    {
        cleanup_carry_staging(&temp, &mut staging);
        return Err(DbError::Message(format!(
            "Code Hangar couldn't finish saving a copy of what Recovery needs, so it didn't start over. Nothing changed. Details: {error}"
        )));
    }
    Ok(())
}

fn create_random_carry_staging(db_path: &Path) -> DbResult<(PathBuf, ExactFile)> {
    let base = recovery_carry_temp_path(db_path);
    for _ in 0..8 {
        let token = secure_token().map_err(|error| DbError::FileRead(error.to_string()))?;
        let path = with_suffix(&base, &format!("-{token}"));
        match ExactFile::create_new(&path, true) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(DbError::FileRead(format!(
                    "Failed to create an exact Recovery staging file: {error}"
                )))
            }
        }
    }
    Err(DbError::FileRead(
        "Failed to allocate a unique Recovery staging file.".to_string(),
    ))
}

fn cleanup_carry_staging(path: &Path, staging: &mut ExactFile) {
    let sidecars = carry_file_set_paths(path)
        .into_iter()
        .skip(1)
        .collect::<Vec<_>>();
    if let Ok(mut files) = ExactFileSet::capture(&sidecars) {
        let _ = files.dispose_remaining();
    }
    let _ = staging.refresh();
    let _ = staging.reacquire_for_delete();
    let _ = staging.dispose();
}

fn write_carry(
    db_path: &Path,
    cipher_key: &str,
    temp: &Path,
    carry_id: &str,
    tables: &[CarryTable],
) -> DbResult<()> {
    let mut conn = Connection::open(db_path)?;
    configure_file_connection(&conn, cipher_key)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS carry KEY ?2",
        params![temp.to_string_lossy().as_ref(), cipher_key],
    )?;
    let filled = fill_carry(&mut conn, carry_id, tables);
    let detached = conn.execute_batch("DETACH DATABASE carry;");
    filled?;
    detached?;
    drop(conn);
    verify_carry_file(temp, cipher_key, Some(carry_id))
}

fn fill_carry(conn: &mut Connection, carry_id: &str, tables: &[CarryTable]) -> DbResult<()> {
    // One file, no write-ahead log: the copy is a single file that can be
    // synced and renamed as a whole.
    conn.query_row("PRAGMA carry.journal_mode = DELETE", [], |row| {
        row.get::<_, String>(0)
    })?;
    conn.execute_batch("PRAGMA carry.synchronous = FULL;")?;
    // One transaction: a consistent snapshot of the live journal, written to
    // the copy all at once.
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE carry.carry_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE carry.carry_table(
           ordinal INTEGER PRIMARY KEY,
           name TEXT NOT NULL UNIQUE,
           create_sql TEXT NOT NULL,
           extra_sql TEXT NOT NULL,
           row_count INTEGER NOT NULL
         );",
    )?;
    for (ordinal, table) in tables.iter().enumerate() {
        let create_sql: Option<String> = tx
            .query_row(
                "SELECT sql FROM main.sqlite_master WHERE type = 'table' AND name = ?1",
                [&table.name],
                |row| row.get(0),
            )
            .optional()?;
        // A table this database never created has nothing to keep.
        let Some(create_sql) = create_sql else {
            continue;
        };
        let extra_sql: Vec<String> = {
            let mut statement = tx.prepare(
                "SELECT sql FROM main.sqlite_master
                 WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL
                 ORDER BY type, name",
            )?;
            let rows = statement
                .query_map([&table.name], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let quoted = quote_identifier(&table.name);
        let filter = table
            .filter
            .as_deref()
            .map(|condition| format!(" WHERE ({condition})"))
            .unwrap_or_default();
        tx.execute_batch(&format!(
            "CREATE TABLE carry.{quoted} AS SELECT * FROM main.{quoted}{filter};"
        ))?;
        let columns = table_columns(&tx, "carry", &table.name)?;
        for column in &table.cleared_columns {
            if columns.iter().any(|found| found == column) {
                tx.execute(
                    &format!(
                        "UPDATE carry.{quoted} SET {} = NULL",
                        quote_identifier(column)
                    ),
                    [],
                )?;
            }
        }
        for column in &table.unlinked_columns {
            if columns.iter().any(|found| found == column) {
                tx.execute(
                    &format!("UPDATE carry.{quoted} SET {} = 0", quote_identifier(column)),
                    [],
                )?;
            }
        }
        let row_count: i64 =
            tx.query_row(&format!("SELECT COUNT(*) FROM carry.{quoted}"), [], |row| {
                row.get(0)
            })?;
        let extra_json = serde_json::to_string(&extra_sql)
            .map_err(|error| DbError::Message(error.to_string()))?;
        tx.execute(
            "INSERT INTO carry.carry_table(ordinal, name, create_sql, extra_sql, row_count)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                ordinal as i64,
                table.name,
                create_sql,
                extra_json,
                row_count
            ],
        )?;
    }
    tx.execute(
        "INSERT INTO carry.carry_meta(key, value)
         VALUES('format', ?1), ('carry_id', ?2), ('created_at', ?3)",
        params![CARRY_FORMAT, carry_id, chrono::Utc::now().to_rfc3339()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Read the copy back through its own connection: it must open with the key,
/// pass SQLite's quick check, carry the expected id (requests saved by earlier
/// versions name none) and hold every row it says it holds.
fn verify_carry_file(path: &Path, cipher_key: &str, carry_id: Option<&str>) -> DbResult<()> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    configure_file_read_connection(&conn, cipher_key)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(DbError::Message(format!(
            "the copy failed its own check ({check})"
        )));
    }
    let format: String = conn.query_row(
        "SELECT value FROM carry_meta WHERE key = 'format'",
        [],
        |row| row.get(0),
    )?;
    if format != CARRY_FORMAT {
        return Err(DbError::Message(format!(
            "the copy uses a format this version can't read ({format})"
        )));
    }
    let stored_id: String = conn.query_row(
        "SELECT value FROM carry_meta WHERE key = 'carry_id'",
        [],
        |row| row.get(0),
    )?;
    if carry_id.is_some_and(|expected| expected != stored_id) {
        return Err(DbError::Message(
            "the copy doesn't carry the id it was written with".to_string(),
        ));
    }
    let tables = carry_manifest(&conn, "main")?;
    for (name, _, _, expected) in tables {
        validate_identifier(&name)?;
        let held: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM main.{}", quote_identifier(&name)),
            [],
            |row| row.get(0),
        )?;
        if held != expected {
            return Err(DbError::Message(format!(
                "the copy of {name} holds {held} rows instead of {expected}"
            )));
        }
    }
    Ok(())
}

type ManifestRow = (String, String, String, i64);

fn carry_manifest(conn: &Connection, schema: &str) -> DbResult<Vec<ManifestRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT name, create_sql, extra_sql, row_count FROM {schema}.carry_table ORDER BY ordinal"
    ))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn authenticated_wipe_plan(
    db_path: &Path,
    request_id: &str,
    extra_paths: impl IntoIterator<Item = PathBuf>,
) -> DbResult<ExactFileSet> {
    let mut paths = database_wipe_paths(db_path);
    paths.extend(extra_paths);
    let mut plan = ExactFileSet::capture_guarded(&paths).map_err(|error| {
        DbError::FileRead(format!(
            "Start over could not acquire every exact file handle before erasing anything: {error}"
        ))
    })?;
    if !plan.contains(db_path) {
        return Err(DbError::Message(
            "The data file the waiting Start over request names isn't there. Nothing was erased."
                .to_string(),
        ));
    }
    let live = live_database_request(db_path).map_err(|error| {
        DbError::Message(format!(
            "Start over couldn't read the current encrypted catalog to check its request: {error}"
        ))
    })?;
    if live.as_deref() != Some(request_id) {
        return Err(DbError::Message(format!(
            "The waiting Start over request does not belong to the current encrypted catalog (the catalog {}). Nothing was erased.",
            if live.is_some() {
                "waits for a different request"
            } else {
                "waits for no request"
            }
        )));
    }
    // The read-only check above may rebuild the WAL index (`-shm`) when the
    // last session left one behind (an unclean exit, a crash): accept that
    // write, never a different object under the name.
    let shm = [with_suffix(db_path, "-shm")];
    plan.reacquire_all_for_delete_accepting_writes_to(&shm)
        .map_err(|error| {
            DbError::FileRead(format!(
                "Start over refused a file that changed after request validation: {error}"
            ))
        })?;
    Ok(plan)
}

/// The request id the live catalog says is waiting, if any.
fn live_database_request(db_path: &Path) -> DbResult<Option<String>> {
    let key_path = super::key_path_for_database(db_path);
    let Some(mut key_file) = ExactFile::open(&key_path).map_err(|error| {
        DbError::FileRead(format!(
            "Start over could not bind the existing database key: {error}"
        ))
    })?
    else {
        return Err(DbError::Message(
            "the database key file is missing".to_string(),
        ));
    };
    let protected = key_file.read_all(64 * 1024).map_err(|error| {
        DbError::FileRead(format!(
            "Start over could not read the bound database key: {error}"
        ))
    })?;
    let (key, _legacy) = super::unprotect_key_material(&protected)?;
    if key.len() != super::DB_KEY_BYTES {
        return Err(DbError::Message(
            "the database key has an unexpected length".to_string(),
        ));
    }
    let cipher_key = super::hex_encode(&key);
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    configure_file_read_connection(&conn, &cipher_key)?;
    let live = conn
        .query_row(
            "SELECT value FROM main.setting WHERE key = ?1",
            [WAITING_REQUEST_SETTING],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    drop(conn);
    key_file.revalidate().map_err(|error| {
        DbError::FileRead(format!(
            "The bound database key changed during Start over validation: {error}"
        ))
    })?;
    Ok(live)
}

fn retry_exact_disposition(attempts: u32, files: &mut ExactFileSet) -> Result<(), String> {
    let attempts = attempts.max(1);
    let mut last_error = None;
    for attempt in 0..attempts {
        if let Err(error) = files.dispose_remaining() {
            last_error = Some(error);
        }
        if files.is_complete() {
            return Ok(());
        }
        if attempt + 1 < attempts {
            sleep(Duration::from_millis(
                (50 * u64::from(attempt + 1)).min(500),
            ));
        }
    }
    Err(format!(
        "The data file couldn't be deleted after {attempts} tries: {}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "a file stayed in place".to_string())
    ))
}

/// Launch step, before any connection opens: apply a waiting start over.
pub fn apply_pending_reset(db_path: &Path) -> PendingResetOutcome {
    apply_pending_reset_erasing(db_path, &[])
}

/// [`apply_pending_reset`], and when the request erases Recovery, also erase
/// these folders next to the data file (plain names such as `edit-snapshots`).
/// They must hold only Code Hangar's own files that nothing but the erased
/// Recovery records can use. Kept Recovery leaves them alone.
pub fn apply_pending_reset_erasing(
    db_path: &Path,
    erased_with_recovery: &[&str],
) -> PendingResetOutcome {
    apply_pending_reset_inner(db_path, DEFAULT_WIPE_ATTEMPTS, erased_with_recovery)
}

/// [`apply_pending_reset_erasing`], plus why nothing was erased when the
/// outcome is [`PendingResetOutcome::NotYetApplied`] (or the copy couldn't be
/// read): the exact step that refused and the operating system's error. Shown
/// as the start-up notice's technical detail, so a refusal on a real machine
/// never has to be guessed again.
pub fn apply_pending_reset_erasing_explained(
    db_path: &Path,
    erased_with_recovery: &[&str],
) -> (PendingResetOutcome, Option<String>) {
    apply_pending_reset_explained(db_path, DEFAULT_WIPE_ATTEMPTS, erased_with_recovery)
}

#[cfg(test)]
pub(crate) fn apply_pending_reset_with_attempts(
    db_path: &Path,
    attempts: u32,
) -> PendingResetOutcome {
    apply_pending_reset_inner(db_path, attempts, &[])
}

fn apply_pending_reset_inner(
    db_path: &Path,
    attempts: u32,
    erased_with_recovery: &[&str],
) -> PendingResetOutcome {
    apply_pending_reset_explained(db_path, attempts, erased_with_recovery).0
}

fn apply_pending_reset_explained(
    db_path: &Path,
    attempts: u32,
    erased_with_recovery: &[&str],
) -> (PendingResetOutcome, Option<String>) {
    let sentinel = reset_sentinel_path(db_path);
    let carry = recovery_carry_path(db_path);
    let armed = recovery_carry_armed_path(db_path);
    // Folders an earlier erase set aside but couldn't delete yet.
    purge_erased_folders(db_path, erased_with_recovery);

    let not_yet = |reason: String| (PendingResetOutcome::NotYetApplied, Some(reason));
    let (request, mut sentinel_file) = match open_request_exact_explained(&sentinel) {
        Ok(Some(request)) => request,
        Ok(None) => return (PendingResetOutcome::NoReset, None),
        Err(reason) => return not_yet(reason),
    };

    match request.mode {
        Request::Erase => {
            let mut extras = carry_file_set_paths(&carry);
            extras.extend(carry_file_set_paths(&recovery_carry_temp_path(db_path)));
            extras.push(legacy_request_temp_path(db_path));
            extras.push(armed.clone());
            let mut wipe = match authenticated_wipe_plan(db_path, &request.request_id, extras) {
                Ok(wipe) => wipe,
                Err(error) => return not_yet(error.to_string()),
            };
            if let Err(reason) = retry_exact_disposition(attempts, &mut wipe) {
                return not_yet(reason);
            }
            // The data file is gone, and with it the only records that could
            // use these folders. Each is renamed first, in one step: the fresh
            // list may create a folder with the same name later, and a copy
            // that can't be deleted now is deleted at a later launch without
            // ever touching the new one.
            let not_retried = set_aside_erased_folders(db_path, erased_with_recovery, attempts);
            let _ = sentinel_file.reacquire_for_delete();
            let _ = sentinel_file.dispose();
            purge_erased_folders(db_path, erased_with_recovery);
            // Never report a full erase while any of it is still on disk.
            let still_on_disk: Vec<String> = folders_still_on_disk(db_path, erased_with_recovery)
                .into_iter()
                .filter(|name| {
                    !not_retried.iter().any(|path| {
                        path.file_name()
                            .and_then(|value| value.to_str())
                            .is_some_and(|leaf| {
                                leaf == name
                                    || leaf.starts_with(&format!("{name}{ERASED_FOLDER_MARK}"))
                            })
                    })
                })
                .collect();
            if still_on_disk.is_empty() && not_retried.is_empty() {
                (PendingResetOutcome::Erased, None)
            } else {
                (
                    PendingResetOutcome::ErasedLeavingFolders {
                        still_on_disk,
                        not_retried,
                    },
                    None,
                )
            }
        }
        Request::Keep { carry_id } => {
            // An earlier launch already wiped and armed this same request but
            // couldn't remove it. Never wipe again (that would only erase the
            // fresh data file that launch made); the import step reports what
            // happened to the copy.
            let already_armed = matches!(
                open_request_exact(&armed),
                Ok(Some((ParsedRequest {
                    mode: Request::Keep { carry_id: ref armed_id },
                    request_id: ref armed_request,
                }, _))) if *armed_id == carry_id && *armed_request == request.request_id
            );
            if already_armed {
                let _ = sentinel_file.reacquire_for_delete();
                let _ = sentinel_file.dispose();
                return (PendingResetOutcome::NoReset, None);
            }
            // An unrelated or malformed occupant under the arm name must be
            // resolved manually before the database is touched. This also
            // makes arm creation a precondition rather than a post-wipe risk.
            if presence(&armed) != Presence::Absent {
                return not_yet(format!(
                    "An unrelated file is in the way: {}",
                    armed.display()
                ));
            }
            let mut wipe =
                match authenticated_wipe_plan(db_path, &request.request_id, std::iter::empty()) {
                    Ok(wipe) => wipe,
                    Err(error) => return not_yet(error.to_string()),
                };
            let mut carry_file = match ExactFile::open_guarded(&carry) {
                Ok(Some(file)) => file,
                Ok(None) => {
                    let _ = sentinel_file.reacquire_for_delete();
                    let _ = sentinel_file.dispose();
                    return (PendingResetOutcome::SkippedCarryMissing, None);
                }
                Err(error) => {
                    return (
                        PendingResetOutcome::CopyNotReadableYet,
                        Some(format!("The saved copy couldn't be opened: {error}")),
                    )
                }
            };
            // The copy is the only complete Recovery once the data file is
            // gone, so it must pass the same check it passed when it was made
            // before anything is erased.
            match check_carry_before_wipe(db_path, &carry, Some(&carry_id)) {
                CarryCheck::Usable => {}
                // Can't be read right now (another program holds it, or the
                // key can't be read): erase nothing and try again next launch.
                CarryCheck::NotNow => {
                    return (
                        PendingResetOutcome::CopyNotReadableYet,
                        Some("The saved copy couldn't be checked right now.".to_string()),
                    )
                }
                CarryCheck::Unusable => {
                    // Damaged, or made for another request. Erase nothing:
                    // the data file still holds every record the copy was made
                    // from, so the copy is redundant.
                    let _ = sentinel_file.reacquire_for_delete();
                    let _ = sentinel_file.dispose();
                    let _ = carry_file.reacquire_for_delete();
                    let _ = carry_file.dispose();
                    let sidecars = carry_file_set_paths(&carry)
                        .into_iter()
                        .skip(1)
                        .collect::<Vec<_>>();
                    if let Ok(mut files) = ExactFileSet::capture(&sidecars) {
                        let _ = files.dispose_remaining();
                    }
                    return (PendingResetOutcome::SkippedCarryUnusable, None);
                }
            }
            if let Err(error) = carry_file.revalidate() {
                return (
                    PendingResetOutcome::CopyNotReadableYet,
                    Some(format!(
                        "The saved copy changed while it was checked: {error}"
                    )),
                );
            }
            if let Err(reason) = retry_exact_disposition(attempts, &mut wipe) {
                return not_yet(reason);
            }
            if let Err(error) = arm(sentinel_file, &armed) {
                // The data file is gone, but no arm marker was written, so
                // nothing is imported automatically. The request and copy are
                // retained for manual recovery. A later catalog lacks this
                // request id and can never be erased by the old marker.
                return (
                    PendingResetOutcome::WipedRecoveryNotBackYet,
                    Some(error.to_string()),
                );
            }
            (PendingResetOutcome::WipedKeepingRecovery, None)
        }
    }
}

/// A folder name Code Hangar may erase next to its data file: one plain path
/// component, never `.`/`..`, a separator or a drive.
fn is_plain_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A real folder, not a link or junction pointing somewhere else. Anything else
/// under that name is left alone.
fn is_plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.is_dir() && !meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// Rename each folder to `<name>.erased-<id>` through its exact native handle.
/// Both a renamed tree and the fallback in-place cleanup get a versioned proof
/// of every original object. Later launches may dispose only a no-follow handle
/// whose volume/file identity and (for files) bytes still match that proof.
/// Anything that cannot be fully proved is retained and reported for manual
/// cleanup; a pathname by itself is never deletion authority.
fn set_aside_erased_folders(db_path: &Path, names: &[&str], attempts: u32) -> Vec<PathBuf> {
    let mut not_retried = Vec::new();
    let Some(data_dir) = db_path.parent() else {
        return not_retried;
    };
    for name in names
        .iter()
        .copied()
        .filter(|name| is_plain_folder_name(name))
    {
        let live = data_dir.join(name);
        if !is_plain_directory(&live) {
            continue;
        }
        let Ok(expected_root) = capture_root_identity(&live) else {
            not_retried.push(live);
            continue;
        };
        let aside = data_dir.join(format!("{name}{ERASED_FOLDER_MARK}{}", new_carry_id()));
        let renamed = retry(
            attempts,
            || match exact_erase::rename_directory_exact_no_replace(&live, &aside, expected_root) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(error) => Err(DbError::Message(error.to_string())),
            },
        );
        if renamed {
            if is_plain_directory(&aside) {
                let proof = erased_folder_proof(&aside);
                if capture_and_write(&aside, &proof, ErasePurpose::AsideTree, expected_root)
                    .is_err()
                {
                    not_retried.push(aside);
                }
            }
            continue;
        }
        let marker = erase_pending_marker(&live);
        if capture_and_write(&live, &marker, ErasePurpose::PendingEntries, expected_root).is_err() {
            not_retried.push(live);
            continue;
        }
        purge_pending_entries(&live);
    }
    not_retried
}

fn erase_pending_marker(folder: &Path) -> PathBuf {
    with_suffix(folder, ERASE_PENDING_SUFFIX)
}

fn erased_folder_proof(folder: &Path) -> PathBuf {
    with_suffix(folder, ERASED_FOLDER_PROOF_SUFFIX)
}

/// Delete only exact objects proved by a current v2 manifest. Legacy,
/// malformed, tampered and unreadable markers are deliberately left in place:
/// they keep the folder visible as a manual leftover but authorize nothing.
fn purge_pending_entries(live: &Path) {
    let marker = erase_pending_marker(live);
    let _ = exact_erase::purge(live, &marker, ErasePurpose::PendingEntries, false);
}

/// Delete every folder an erase set aside (`<name>.erased-*`), and what an
/// erase listed inside a folder it couldn't set aside. Best effort: what can't
/// be deleted now is tried again at the next launch.
fn purge_erased_folders(db_path: &Path, names: &[&str]) {
    let Some(data_dir) = db_path.parent() else {
        return;
    };
    let names: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| is_plain_folder_name(name))
        .collect();
    for name in &names {
        let live = data_dir.join(name);
        if presence(&erase_pending_marker(&live)) != Presence::Absent {
            purge_pending_entries(&live);
        }
    }
    for path in set_aside_folders(data_dir, &names) {
        let proof = erased_folder_proof(&path);
        if let Err(_error) = exact_erase::purge(&path, &proof, ErasePurpose::AsideTree, true) {
            #[cfg(test)]
            eprintln!("exact aside purge refused {}: {_error}", path.display());
        }
    }
}

/// Folders named `<name>.erased-<id>` for one of `names`.
fn set_aside_folders(data_dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    let prefixes: Vec<String> = names
        .iter()
        .map(|name| format!("{name}{ERASED_FOLDER_MARK}"))
        .collect();
    if prefixes.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(data_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|file_name| {
                prefixes.iter().any(|prefix| {
                    file_name
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| !rest.is_empty())
                })
            })
        })
        .map(|entry| entry.path())
        .filter(|path| is_plain_directory(path))
        .collect()
}

/// The folders erased with Recovery that still hold something the erase
/// meant to delete and a later launch deletes: listed but not deleted yet, or
/// set aside but not deleted yet.
fn folders_still_on_disk(db_path: &Path, names: &[&str]) -> Vec<String> {
    let Some(data_dir) = db_path.parent() else {
        return Vec::new();
    };
    names
        .iter()
        .copied()
        .filter(|name| is_plain_folder_name(name))
        .filter(|name| {
            presence(&erase_pending_marker(&data_dir.join(name))) != Presence::Absent
                || !set_aside_folders(data_dir, &[name]).is_empty()
        })
        .map(str::to_string)
        .collect()
}

/// True when `entry` directly inside `folder` is left over from "Erase
/// Recovery too" and is still waiting to be deleted: it must not be read as
/// current data. A file with the same name written after the erase is not.
pub fn is_erase_pending(folder: &Path, entry: &str) -> bool {
    let marker = erase_pending_marker(folder);
    match entry_is_pending(folder, &marker, entry) {
        Ok(pending) => pending,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        // Fails closed for preview/index exclusion. A legacy, malformed,
        // tampered or temporarily unreadable proof never authorizes deletion,
        // but its named entry remains excluded until a person cleans it up.
        Err(_) => true,
    }
}

/// What the request file next to this data file says, without changing it.
pub fn pending_start_over(db_path: &Path) -> PendingStartOver {
    match read_request(&reset_sentinel_path(db_path)) {
        Ok(None) => PendingStartOver::None,
        Ok(Some(ParsedRequest {
            mode: Request::Keep { .. },
            ..
        })) => PendingStartOver::Waiting {
            keep_recovery: Some(true),
        },
        Ok(Some(ParsedRequest {
            mode: Request::Erase,
            ..
        })) => PendingStartOver::Waiting {
            keep_recovery: Some(false),
        },
        // Fails closed like `start_over_pending`: a request that can't be read
        // still counts as waiting.
        Err(()) => PendingStartOver::Waiting {
            keep_recovery: None,
        },
    }
}

/// Turn the already-bound request into the arm marker. Promotion is requested
/// through that handle and never replaces a destination. The fallback creates
/// a brand-new armed leaf, reads it back, then deletes only the bound request.
fn arm(mut sentinel: ExactFile, armed: &Path) -> std::io::Result<()> {
    let body = sentinel.read_all(MAX_REQUEST_BYTES)?;
    if sentinel.reacquire_for_delete().is_ok() && sentinel.rename_no_replace(armed).is_ok() {
        return Ok(());
    }
    let mut armed_file = ExactFile::create_new(armed, false)?;
    if let Err(error) = armed_file.write_all_synced(&body) {
        let _ = armed_file.dispose();
        return Err(error);
    }
    let _ = sentinel.reacquire_for_delete();
    let _ = sentinel.dispose();
    Ok(())
}

/// What the pre-wipe check found about a Keep Recovery copy.
enum CarryCheck {
    /// Opens with the key, passes its check, carries the request's id and
    /// holds every row it lists.
    Usable,
    /// Can't be checked right now (another program holds it, or the key
    /// can't be read). Try again at the next launch.
    NotNow,
    /// Checked and not usable: damaged, or made for a different request.
    Unusable,
}

/// The data file's key, read without ever creating or re-saving one.
fn read_existing_key(db_path: &Path) -> Option<String> {
    let mut file = ExactFile::open(&super::key_path_for_database(db_path)).ok()??;
    let protected = file.read_all(64 * 1024).ok()?;
    let (key, _was_legacy) = super::unprotect_key_material(&protected).ok()?;
    (key.len() == super::DB_KEY_BYTES).then(|| super::hex_encode(&key))
}

/// An error that says the copy can't be read right now, not that it is bad.
fn is_passing_problem(error: &DbError) -> bool {
    use rusqlite::ErrorCode;
    match error {
        DbError::Sqlite(rusqlite::Error::SqliteFailure(failure, _)) => matches!(
            failure.code,
            ErrorCode::CannotOpen
                | ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::SystemIoFailure
                | ErrorCode::PermissionDenied
                | ErrorCode::OutOfMemory
                | ErrorCode::FileLockingProtocolFailed
                | ErrorCode::OperationInterrupted
        ),
        _ => false,
    }
}

fn check_carry_before_wipe(db_path: &Path, carry: &Path, carry_id: Option<&str>) -> CarryCheck {
    let Some(key) = read_existing_key(db_path) else {
        return CarryCheck::NotNow;
    };
    match verify_carry_file(carry, &key, carry_id) {
        Ok(()) => CarryCheck::Usable,
        Err(error) if is_passing_problem(&error) => CarryCheck::NotNow,
        Err(_) => CarryCheck::Unusable,
    }
}

fn imported_marker(conn: &Connection) -> DbResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM main.setting WHERE key = ?1",
            [RECOVERY_IMPORTED_SETTING],
            |row| row.get(0),
        )
        .optional()?)
}

fn missing_copy_error(state: Presence) -> DbError {
    DbError::Message(match state {
        Presence::Absent => "The saved copy of what Recovery needs is missing.".to_string(),
        _ => "The saved copy of what Recovery needs can't be read right now.".to_string(),
    })
}

pub(crate) fn import_carry(db_path: &Path, cipher_key: &str) -> CarryImportOutcome {
    let armed = recovery_carry_armed_path(db_path);
    let carry = recovery_carry_path(db_path);
    let (marker, mut armed_file) =
        match open_request_exact(&armed) {
            Ok(Some(value)) => value,
            Ok(None) => return CarryImportOutcome::NothingPending,
            Err(()) => return CarryImportOutcome::Failed {
                carry_path: carry,
                error:
                    "The marker next to the saved copy is not a valid current Code Hangar request."
                        .to_string(),
            },
        };
    let expected_id = match marker.mode {
        Request::Keep { carry_id }
            if carry_id == marker.request_id && valid_request_id(&carry_id) =>
        {
            carry_id
        }
        _ => {
            return CarryImportOutcome::Failed {
                carry_path: carry,
                error: "The marker next to the saved copy does not authorize a Recovery import."
                    .to_string(),
            }
        }
    };
    let mut carry_file = match ExactFile::open_guarded(&carry) {
        Ok(value) => value,
        Err(error) => {
            return CarryImportOutcome::Failed {
                carry_path: carry,
                error: format!("The saved Recovery copy cannot be bound safely ({error})."),
            }
        }
    };
    match import_into(db_path, cipher_key, &carry, &expected_id) {
        Ok(step) => {
            // Only after the rows are committed and counted: the copy first,
            // then the request if an earlier step couldn't remove it, then the
            // marker. A stop in between is recognised next launch.
            let copy_removed = carry_file.as_mut().is_none_or(|file| {
                file.revalidate()
                    .and_then(|()| file.reacquire_for_delete())
                    .and_then(|()| file.dispose())
                    .is_ok()
            });
            let sidecars = carry_file_set_paths(&carry)
                .into_iter()
                .skip(1)
                .collect::<Vec<_>>();
            let sidecars_removed = ExactFileSet::capture(&sidecars)
                .and_then(|mut files| files.dispose_remaining())
                .is_ok();
            if copy_removed && sidecars_removed && remove_applied_request(db_path, &expected_id) {
                let _ = armed_file.reacquire_for_delete();
                let _ = armed_file.dispose();
            }
            // Otherwise the marker stays with the request, so the next launch
            // still knows this request was applied and never erases again.
            match step {
                ImportStep::Imported(rows) => CarryImportOutcome::Imported { rows },
                ImportStep::AlreadyImported => CarryImportOutcome::AlreadyImported,
            }
        }
        Err(error) => CarryImportOutcome::Failed {
            carry_path: carry,
            error: error.to_string(),
        },
    }
}

/// Remove the request file when it is the Keep request this import finished
/// (arming copies it when it can't rename it). True when no such request is
/// left; a request for anything else is never touched. A request saved by an
/// earlier version carries no id, and neither does its marker: only one
/// request waits at a time, so that request is the one this import finished.
fn remove_applied_request(db_path: &Path, carry_id: &str) -> bool {
    let sentinel = reset_sentinel_path(db_path);
    match open_request_exact(&sentinel) {
        Ok(None) => true,
        Ok(Some((
            ParsedRequest {
                mode: Request::Keep { carry_id: ref id },
                ref request_id,
            },
            mut file,
        ))) if id == carry_id && request_id == carry_id => file
            .reacquire_for_delete()
            .and_then(|()| file.dispose())
            .is_ok(),
        Ok(Some(_)) => true,
        Err(()) => false,
    }
}

fn import_into(
    db_path: &Path,
    cipher_key: &str,
    carry: &Path,
    expected_id: &str,
) -> DbResult<ImportStep> {
    let mut conn = Connection::open(db_path)?;
    configure_file_connection(&conn, cipher_key)?;
    // Copy the rows exactly as they were. They were valid in the database they
    // came from, whatever order their tables are listed in.
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let marker = imported_marker(&conn)?;
    if marker.as_deref() == Some(expected_id) {
        return Ok(ImportStep::AlreadyImported);
    }
    match presence(carry) {
        Presence::Present => {}
        state => return Err(missing_copy_error(state)),
    }
    conn.execute(
        "ATTACH DATABASE ?1 AS carry KEY ?2",
        params![carry.to_string_lossy().as_ref(), cipher_key],
    )?;
    let imported = import_attached(&mut conn, expected_id);
    let _ = conn.execute_batch("DETACH DATABASE carry;");
    imported
}

fn import_attached(conn: &mut Connection, expected_id: &str) -> DbResult<ImportStep> {
    let format: String = conn.query_row(
        "SELECT value FROM carry.carry_meta WHERE key = 'format'",
        [],
        |row| row.get(0),
    )?;
    if format != CARRY_FORMAT {
        return Err(DbError::Message(format!(
            "The saved copy of what Recovery needs uses a format this version can't read ({format})."
        )));
    }
    let carry_id: String = conn.query_row(
        "SELECT value FROM carry.carry_meta WHERE key = 'carry_id'",
        [],
        |row| row.get(0),
    )?;
    if expected_id != carry_id {
        return Err(DbError::Message(
            "The saved copy of what Recovery needs belongs to a different start over.".to_string(),
        ));
    }
    let tables = carry_manifest(conn, "carry")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Checked inside the write lock, so two processes starting at once can
    // never both import the same copy.
    if imported_marker(&tx)?.as_deref() == Some(carry_id.as_str()) {
        return Ok(ImportStep::AlreadyImported);
    }
    let mut rows = 0_u64;
    for (name, create_sql, extra_sql, expected_rows) in &tables {
        validate_identifier(name)?;
        let quoted = quote_identifier(name);
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type = 'table' AND name = ?1)",
            [name],
            |row| row.get(0),
        )?;
        if !exists {
            // The table's own definition, indexes and triggers, exactly as the
            // old database had them. Unqualified names create them in `main`.
            tx.execute_batch(create_sql)?;
            let extra: Vec<String> = serde_json::from_str(extra_sql)
                .map_err(|error| DbError::Message(error.to_string()))?;
            for statement in extra {
                tx.execute_batch(&statement)?;
            }
        } else if *expected_rows > 0 {
            // The fresh database starts every id again at 1. Rows written
            // after the start over would share ids with the saved ones, so
            // the saved rows are never mixed in with them. File actions and
            // edits refuse while a copy waits, so this only guards against a
            // writer that missed that check.
            let present: i64 =
                tx.query_row(&format!("SELECT COUNT(*) FROM main.{quoted}"), [], |row| {
                    row.get(0)
                })?;
            if present > 0 {
                return Err(DbError::Message(format!(
                    "{name} already has {present} rows written after the start over, so its {expected_rows} saved rows can't be added without clashing. Nothing was imported."
                )));
            }
        }
        let held: i64 =
            tx.query_row(&format!("SELECT COUNT(*) FROM carry.{quoted}"), [], |row| {
                row.get(0)
            })?;
        if held != *expected_rows {
            return Err(DbError::Message(format!(
                "The saved copy of {name} is incomplete: {held} of {expected_rows} rows."
            )));
        }
        let main_columns = table_columns(&tx, "main", name)?;
        let carry_columns = table_columns(&tx, "carry", name)?;
        if let Some(missing) = carry_columns
            .iter()
            .find(|column| !main_columns.contains(column))
        {
            return Err(DbError::Message(format!(
                "{name} in this database has no column {missing}, so its saved rows can't be copied back."
            )));
        }
        let list = carry_columns
            .iter()
            .map(|column| quote_identifier(column))
            .collect::<Vec<_>>()
            .join(", ");
        let copied = tx.execute(
            &format!("INSERT INTO main.{quoted} ({list}) SELECT {list} FROM carry.{quoted}"),
            [],
        )?;
        if copied as i64 != *expected_rows {
            return Err(DbError::Message(format!(
                "Only {copied} of {expected_rows} saved rows of {name} could be copied back."
            )));
        }
        rows = rows.saturating_add(copied as u64);
    }
    tx.execute(
        "INSERT INTO main.setting(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![RECOVERY_IMPORTED_SETTING, carry_id],
    )?;
    tx.commit()?;
    Ok(ImportStep::Imported(rows))
}

/// Cancel a start over that is still waiting (usually because another program
/// kept the data file open at the last launch). Only withdraws a request made
/// from the data file that is open now: that file still holds everything the
/// request would erase, so withdrawing it loses nothing.
fn cancel_waiting(db: &Db, db_path: &Path) -> DbResult<StartOverCancelOutcome> {
    let sentinel = reset_sentinel_path(db_path);
    let (request, mut sentinel_file) = match open_request_exact(&sentinel) {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(StartOverCancelOutcome::NothingWaiting),
        Err(()) => return Err(DbError::Message(CANCEL_UNREADABLE.to_string())),
    };
    let live: Option<String> = db.with_read_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT value FROM main.setting WHERE key = ?1",
                [WAITING_REQUEST_SETTING],
                |row| row.get(0),
            )
            .optional()?)
    })?;
    match live {
        Some(live) if live == request.request_id => {}
        // The open file never saw this request: an earlier launch already
        // deleted the file it was made from (a kept-Recovery request whose
        // launch stopped before it could finish).
        None => return Err(DbError::Message(CANCEL_ALREADY_ERASED.to_string())),
        Some(_) => return Err(DbError::Message(CANCEL_CANT_CONFIRM.to_string())),
    }
    // Withdraw the request first. If the app stops right after, any copy left
    // behind is unauthenticated, ignored and retained for manual cleanup.
    sentinel_file
        .reacquire_for_delete()
        .and_then(|()| sentinel_file.dispose())
        .map_err(|error| {
            DbError::Message(format!(
                "Code Hangar couldn't cancel the start over. Nothing changed. Details: {error}"
            ))
        })?;
    let kept_recovery = matches!(request.mode, Request::Keep { .. });
    let mut recovery_copy_removed = false;
    // The copy belongs to this request unless an earlier start over's copy is
    // still waiting to be imported (keeping is refused while one waits, so
    // that copy can only sit next to an erase request).
    if kept_recovery && presence(&recovery_carry_armed_path(db_path)) == Presence::Absent {
        let carry = recovery_carry_path(db_path);
        let _ = remove_carry_file_set(&carry);
        recovery_copy_removed = presence(&carry) == Presence::Absent;
    }
    // Best effort: request ids are never reused, so a leftover marker is harmless.
    let _ = db.with_writer(|conn| {
        conn.execute(
            "DELETE FROM main.setting WHERE key = ?1",
            [WAITING_REQUEST_SETTING],
        )?;
        Ok(())
    });
    Ok(StartOverCancelOutcome::Cancelled {
        kept_recovery,
        recovery_copy_removed,
    })
}

impl Db {
    /// Withdraw a start over that is still waiting for the next launch. The
    /// data file, and with it every project, setting and Recovery record, stays
    /// exactly as it is. Refuses (and changes nothing) when it can't prove the
    /// request was made from the data file open now. In-memory databases never
    /// have a waiting request.
    pub fn cancel_pending_start_over(&self) -> DbResult<StartOverCancelOutcome> {
        match self.path.as_deref() {
            Some(path) => cancel_waiting(self, path),
            None => Ok(StartOverCancelOutcome::NothingWaiting),
        }
    }

    /// After the database opens: bring back the Recovery records a
    /// keep-Recovery start over saved. Runs before the app is marked ready, so
    /// nothing reads an empty Recovery in between. In-memory databases never
    /// have a copy.
    pub fn import_pending_recovery_carry(&self) -> CarryImportOutcome {
        match (self.path.as_deref(), self.cipher_key.as_deref()) {
            (Some(path), Some(key)) => import_carry(path, key),
            _ => CarryImportOutcome::NothingPending,
        }
    }

    /// True if any of these tables exists in this database.
    pub fn has_any_table(&self, names: &[&str]) -> DbResult<bool> {
        self.with_read_conn(|conn| {
            for name in names {
                let exists: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [name],
                    |row| row.get(0),
                )?;
                if exists {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// A small stand-in for the mutation journal: a parent table, a child table
    /// with a foreign key, an index, a column that names catalog nodes, a table
    /// whose rows are not kept, and a filtered table.
    const JOURNAL: &str = "
        CREATE TABLE IF NOT EXISTS op (
          id INTEGER PRIMARY KEY,
          kind TEXT NOT NULL,
          target_node_id INTEGER,
          plan_json TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS op_item (
          id INTEGER PRIMARY KEY,
          op_id INTEGER NOT NULL REFERENCES op(id),
          node_id INTEGER,
          from_path TEXT,
          to_path TEXT,
          status TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_op_item_op ON op_item(op_id, status);
        CREATE TABLE IF NOT EXISTS snap (id INTEGER PRIMARY KEY, node_id INTEGER NOT NULL, bk INTEGER);
        CREATE TABLE IF NOT EXISTS bk (id INTEGER PRIMARY KEY, destination TEXT NOT NULL);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_bk_destination ON bk(destination);
    ";

    fn journal_tables() -> Vec<CarryTable> {
        vec![
            CarryTable {
                name: "op".into(),
                filter: None,
                cleared_columns: vec!["target_node_id".into()],
                unlinked_columns: vec![],
            },
            CarryTable {
                name: "op_item".into(),
                filter: None,
                cleared_columns: vec!["node_id".into()],
                unlinked_columns: vec![],
            },
            CarryTable {
                name: "bk".into(),
                filter: Some("id NOT IN (SELECT bk FROM main.snap WHERE bk IS NOT NULL)".into()),
                cleared_columns: vec![],
                unlinked_columns: vec![],
            },
            CarryTable {
                name: "snap".into(),
                filter: Some("0".into()),
                cleared_columns: vec![],
                unlinked_columns: vec![],
            },
            // Listed but never created in this database: nothing to keep.
            CarryTable {
                name: "never_created".into(),
                filter: None,
                cleared_columns: vec![],
                unlinked_columns: vec![],
            },
        ]
    }

    fn seed_journal(db: &Db) {
        db.with_writer(|conn| {
            conn.execute_batch(JOURNAL)?;
            conn.execute_batch(
                "INSERT INTO op(id, kind, target_node_id, plan_json)
                   VALUES (1, 'move', 900, '{\"target\":{\"path\":\"C:\\\\proj\"}}'),
                          (2, 'restore', 901, '{}');
                 INSERT INTO op_item(id, op_id, node_id, from_path, to_path, status)
                   VALUES (10, 1, 900, 'C:\\proj\\a.txt', 'D:\\held\\a.txt', 'done'),
                          (11, 1, 902, 'C:\\proj\\b.txt', 'D:\\held\\b.txt', 'done'),
                          (12, 2, 900, 'D:\\held\\a.txt', 'C:\\proj\\a.txt', 'done');
                 INSERT INTO bk(id, destination) VALUES (1, 'D:\\backup'), (2, 'D:\\snapshots\\1');
                 INSERT INTO snap(id, node_id, bk) VALUES (1, 900, 2);",
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn add_real_project(db: &Db, dir: &Path) -> PathBuf {
        let project_dir = dir.join("realproj");
        fs::create_dir_all(&project_dir).unwrap();
        let file_path = project_dir.join("README.md");
        fs::write(&file_path, "# Real").unwrap();
        db.roots_add(&project_dir.to_string_lossy()).unwrap();
        let files = [hangar_core::ScannedFile {
            absolute_path: file_path.to_string_lossy().to_string(),
            relative_path: "README.md".to_string(),
            display_path: "README.md".to_string(),
            display_name: "README.md".to_string(),
            item_kind: "file".to_string(),
            is_markdown: false,
            is_context: false,
            is_sensitive: false,
            protected_level: None,
            child_count: 0,
            fully_scanned: true,
            collapse_default: false,
            scan_error: None,
            identity: None,
            body: None,
            body_unchanged: false,
        }];
        db.load_scanned_root(&project_dir.to_string_lossy(), &files, None)
            .unwrap();
        project_dir
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.with_read_conn(|conn| Ok(conn.query_row(sql, [], |row| row.get(0))?))
            .unwrap()
    }

    fn table_exists(db: &Db, name: &str) -> bool {
        db.has_any_table(&[name]).unwrap()
    }

    /// Simulate a restart: close every connection, run the launch step, reopen,
    /// then import, exactly in the order `AppState::open` does.
    fn restart(db: Db, db_path: &Path) -> (Db, PendingResetOutcome, CarryImportOutcome) {
        restart_with(db, db_path, || {})
    }

    /// [`restart`], with `between` run after the launch step and before the
    /// fresh database opens (for example, the copy is damaged after the wipe).
    fn restart_with(
        db: Db,
        db_path: &Path,
        between: impl FnOnce(),
    ) -> (Db, PendingResetOutcome, CarryImportOutcome) {
        drop(db);
        let reset = apply_pending_reset_with_attempts(db_path, 3);
        between();
        let reopened = Db::open(db_path).unwrap();
        let import = reopened.import_pending_recovery_carry();
        (reopened, reset, import)
    }

    #[test]
    fn only_the_canonical_versioned_request_grammar_is_accepted() {
        let request_id = "ab".repeat(32);
        let other_id = "cd".repeat(32);
        let erase = Request::Erase;
        let keep = Request::Keep {
            carry_id: request_id.clone(),
        };
        assert_eq!(
            parse_request(request_body(&erase, &request_id).as_bytes()),
            Ok(ParsedRequest {
                mode: erase,
                request_id: request_id.clone(),
            })
        );
        assert_eq!(
            parse_request(request_body(&keep, &request_id).as_bytes()),
            Ok(ParsedRequest {
                mode: keep,
                request_id: request_id.clone(),
            })
        );

        let invalid = [
            "reset-pending\n".to_string(),
            format!("code-hangar-start-over/v1\n{ERASE_LINE}\nrequest={request_id}\n"),
            format!("{REQUEST_HEADER}\nrequest={request_id}\n{ERASE_LINE}\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={request_id}\n{ERASE_LINE}\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={request_id}\nrequest={request_id}\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={request_id}\nunknown=value\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={request_id}\ncarry={request_id}\n"),
            format!("{REQUEST_HEADER}\n{KEEP_LINE}\nrequest={request_id}\n"),
            format!("{REQUEST_HEADER}\n{KEEP_LINE}\nrequest={request_id}\ncarry={other_id}\n"),
            format!("{REQUEST_HEADER}\n{KEEP_LINE}\nrequest={request_id}\ncarry={request_id}\ncarry={request_id}\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={}\n", request_id.to_uppercase()),
            format!("{REQUEST_HEADER}\n {ERASE_LINE}\nrequest={request_id}\n"),
            format!("{REQUEST_HEADER}\n{ERASE_LINE}\nrequest={request_id}"),
        ];
        for document in invalid {
            assert!(
                parse_request(document.as_bytes()).is_err(),
                "unexpectedly accepted {document:?}"
            );
        }
    }

    #[test]
    fn garbage_and_legacy_markers_never_authorize_a_wipe() {
        let dir = tempdir().unwrap();
        let cases: [(&str, &[u8]); 2] = [
            ("garbage", b"this is not a request\n"),
            ("legacy", b"erase-recovery\n"),
        ];
        for (name, document) in cases {
            let case_dir = dir.path().join(name);
            fs::create_dir_all(&case_dir).unwrap();
            let db_path = case_dir.join("inventory.sqlite3");
            let db = Db::open(&db_path).unwrap();
            seed_journal(&db);
            drop(db);
            let sentinel = reset_sentinel_path(&db_path);
            fs::write(&sentinel, document).unwrap();

            assert_eq!(
                apply_pending_reset_with_attempts(&db_path, 2),
                PendingResetOutcome::NotYetApplied
            );
            assert_eq!(fs::read(&sentinel).unwrap(), document);
            let db = Db::open(&db_path).unwrap();
            assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        }
    }

    #[test]
    fn a_forged_canonical_request_id_never_authorizes_a_wipe() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        let live = live_request_marker(&db);
        let forged = if live == "a".repeat(64) {
            "b".repeat(64)
        } else {
            "a".repeat(64)
        };
        let sentinel = reset_sentinel_path(&db_path);
        let forged_body = request_body(&Request::Erase, &forged);
        fs::write(&sentinel, &forged_body).unwrap();
        drop(db);

        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), forged_body);
        let db = Db::open(&db_path).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    #[cfg(windows)]
    #[test]
    fn a_hard_link_at_the_legacy_request_temp_never_truncates_its_victim() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "private victim bytes").unwrap();
        fs::hard_link(&victim, request_temp_path(&db_path)).unwrap();
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);

        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "private victim bytes");
        drop(db);
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "private victim bytes");
        assert!(db_path.exists());
        assert!(reset_sentinel_path(&db_path).exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_hard_link_at_the_arm_name_blocks_before_any_wipe() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "private victim bytes").unwrap();
        fs::hard_link(&victim, recovery_carry_armed_path(&db_path)).unwrap();
        drop(db);

        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "private victim bytes");
        assert!(db_path.exists());
        assert!(recovery_carry_path(&db_path).exists());
        assert!(reset_sentinel_path(&db_path).exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_hard_linked_database_is_refused_before_any_wipe() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let alias = dir.path().join("database-alias.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        fs::hard_link(&db_path, &alias).unwrap();

        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert!(db_path.exists());
        assert!(alias.exists());
        assert!(reset_sentinel_path(&db_path).exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_hard_linked_database_sidecar_is_refused_before_any_wipe() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let sidecar = database_wipe_paths(&db_path)
            .into_iter()
            .skip(1)
            .find(|path| !path.exists())
            .expect("one database sidecar name must be free after close");
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "private victim bytes").unwrap();
        fs::hard_link(&victim, &sidecar).unwrap();

        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "private victim bytes");
        assert!(sidecar.exists());
        assert!(db_path.exists());
        assert!(reset_sentinel_path(&db_path).exists());
    }

    #[test]
    fn keep_recovery_round_trip_restores_the_journal_into_a_fresh_database() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let project_dir = add_real_project(&db, dir.path());
        seed_journal(&db);

        let removed = db
            .start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        assert_eq!(removed, 1);
        assert!(start_over_pending(&db_path));
        assert!(recovery_carry_path(&db_path).exists());
        assert!(!recovery_carry_armed_path(&db_path).exists());
        assert!(
            !recovery_carry_temp_path(&db_path).exists(),
            "the temporary copy must be renamed, never left behind"
        );

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 6 });
        assert!(!start_over_pending(&db_path));
        assert!(!recovery_carry_pending(&db_path));
        assert!(!recovery_carry_path(&db_path).exists());

        // The catalog is fresh: the real project is gone, the demos are back.
        let projects = db.projects_list().unwrap();
        assert!(projects
            .iter()
            .all(|project| project.path != project_dir.to_string_lossy()));
        assert!(!projects.is_empty(), "demo projects come back fresh");
        assert!(
            project_dir.join("README.md").exists(),
            "files on disk are never touched"
        );

        // The journal rows are back, with their ids and paths.
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op"), 2);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op_item WHERE id = 11 AND to_path = 'D:\\held\\b.txt'"
            ),
            1
        );
        // Catalog node ids are cleared: a new scan reuses them for other files.
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op WHERE target_node_id IS NOT NULL"
            ),
            0
        );
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op_item WHERE node_id IS NOT NULL"
            ),
            0
        );
        // Filters: the snapshot's backup is not kept, the other backup is.
        assert_eq!(count(&db, "SELECT COUNT(*) FROM bk"), 1);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM bk WHERE destination = 'D:\\backup'"
            ),
            1
        );
        // A table whose rows are not kept exists (same schema) but is empty.
        assert!(table_exists(&db, "snap"));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM snap"), 0);
        assert!(!table_exists(&db, "never_created"));
        // Indexes and constraints come back with the tables.
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index'
                 AND name IN ('idx_op_item_op', 'idx_bk_destination')"
            ),
            2
        );
        let duplicate = db.with_writer(|conn| {
            Ok(conn.execute("INSERT INTO bk(destination) VALUES ('D:\\backup')", [])?)
        });
        assert!(
            duplicate.is_err(),
            "the unique index must be enforced again"
        );
        // The import recorded itself.
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM setting WHERE key = 'start_over.recovery_imported'"
            ),
            1
        );
    }

    #[test]
    fn erase_recovery_wipes_the_journal_with_everything_else() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        add_real_project(&db, dir.path());
        seed_journal(&db);

        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        assert!(start_over_pending(&db_path));
        assert!(
            !recovery_carry_path(&db_path).exists(),
            "erase never writes a copy"
        );

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::Erased);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        for table in ["op", "op_item", "bk", "snap"] {
            assert!(!table_exists(&db, table), "{table} must be gone");
        }
        assert!(!start_over_pending(&db_path));
    }

    /// Field bug, 2 Nov 2026: the last session left `-wal` and `-shm` behind
    /// (process killed, or exited with a connection open). The request check
    /// opens the catalog read-only, SQLite rebuilds the `-shm` index, and the
    /// exact-handle plan used to refuse it as "changed", so every launch said
    /// "Start over hasn't happened yet" and named nothing.
    #[test]
    fn a_catalog_left_with_wal_and_shm_by_an_unclean_exit_is_still_erased() {
        let dir = tempdir().unwrap();
        let live_dir = dir.path().join("live");
        let left_dir = dir.path().join("left");
        fs::create_dir_all(&live_dir).unwrap();
        fs::create_dir_all(&left_dir).unwrap();
        let live_path = live_dir.join("inventory.sqlite3");
        let db_path = left_dir.join("inventory.sqlite3");
        let db = Db::open(&live_path).unwrap();
        add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        // What an unclean exit leaves: every file exactly as it is while the
        // catalog is still open, -wal and -shm included.
        for suffix in ["", "-wal", "-shm", ".key.dpapi", ".reset-pending"] {
            let from = with_suffix(&live_path, suffix);
            if from.exists() {
                fs::copy(&from, with_suffix(&db_path, suffix)).unwrap();
            }
        }
        drop(db);
        let shm = with_suffix(&db_path, "-shm");
        assert!(shm.exists(), "the unclean exit leaves the WAL index");
        assert!(start_over_pending(&db_path));

        let (outcome, reason) = apply_pending_reset_explained(&db_path, 3, &[]);
        assert_eq!(outcome, PendingResetOutcome::Erased, "refused: {reason:?}");
        assert_eq!(reason, None);
        for suffix in ["", "-wal", "-shm", ".reset-pending"] {
            assert!(
                !with_suffix(&db_path, suffix).exists(),
                "{suffix} must be gone"
            );
        }
    }

    #[test]
    fn a_refused_start_over_says_which_step_refused_and_why() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        db.start_over(StartOverMode::EraseRecovery, &[]).unwrap();
        // Another program still holds the database open (SQLite shares no
        // delete on Windows).
        let holder = Db::open(&db_path).unwrap();
        drop(db);
        if !cfg!(windows) {
            return;
        }
        let (outcome, reason) = apply_pending_reset_explained(&db_path, 2, &[]);
        assert_eq!(outcome, PendingResetOutcome::NotYetApplied);
        let reason = reason.expect("a refusal names its cause");
        assert!(
            reason.contains("inventory.sqlite3") || reason.contains("couldn't be deleted"),
            "{reason}"
        );
        drop(holder);
        assert_eq!(
            apply_pending_reset_explained(&db_path, 2, &[]),
            (PendingResetOutcome::Erased, None)
        );
    }

    #[test]
    fn erase_after_a_failed_keep_import_deletes_the_waiting_copy() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        // Damage the copy after the wipe so the import fails and stays pending.
        let (db, reset, import) = restart_with(db, &db_path, || {
            fs::write(recovery_carry_path(&db_path), b"not a database").unwrap();
        });
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert!(matches!(import, CarryImportOutcome::Failed { .. }));
        assert!(recovery_carry_pending(&db_path));

        // Keeping again is refused: it would replace the waiting copy.
        let refused = db
            .start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap_err();
        assert!(
            refused.to_string().contains("Erase Recovery too"),
            "{refused}"
        );

        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        let (_db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::Erased);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(!recovery_carry_path(&db_path).exists());
        assert!(!recovery_carry_pending(&db_path));
    }

    #[test]
    fn a_copy_without_a_request_is_left_for_manual_cleanup_and_database_is_untouched() {
        // The app stopped after the copy was written but before the request
        // was saved: nothing was wiped, so the journal is still in the database.
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        fs::remove_file(reset_sentinel_path(&db_path)).unwrap();

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(
            recovery_carry_path(&db_path).exists(),
            "an unauthenticated pathname is not cleanup authority"
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op WHERE target_node_id IS NOT NULL"
            ),
            2,
            "nothing was imported over the untouched journal"
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM scan_root"), 1);
    }

    #[test]
    fn unauthenticated_legacy_temps_are_never_deleted_or_imported() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        drop(db);
        fs::write(recovery_carry_temp_path(&db_path), b"partial").unwrap();
        fs::write(request_temp_path(&db_path), b"partial").unwrap();

        let (db, reset, import) = restart(Db::open(&db_path).unwrap(), &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(recovery_carry_temp_path(&db_path).exists());
        assert!(request_temp_path(&db_path).exists());
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    #[test]
    fn a_stop_after_the_wipe_without_an_arm_requires_manual_recovery() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        // The launch deleted the database, then stopped before arming.
        wipe_database_files(&db_path).unwrap();
        assert!(start_over_pending(&db_path));

        let reset = apply_pending_reset_with_attempts(&db_path, 3);
        assert_eq!(reset, PendingResetOutcome::NotYetApplied);
        assert!(reset_sentinel_path(&db_path).exists());
        assert!(recovery_carry_path(&db_path).exists());
    }

    #[test]
    fn a_stop_after_the_import_commit_never_imports_twice() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 3),
            PendingResetOutcome::WipedKeepingRecovery
        );
        let db = Db::open(&db_path).unwrap();
        // Import, then put the copy and its marker back as if the app had
        // stopped before cleaning up.
        let carry_bytes = fs::read(recovery_carry_path(&db_path)).unwrap();
        let armed_bytes = fs::read(recovery_carry_armed_path(&db_path)).unwrap();
        assert_eq!(
            db.import_pending_recovery_carry(),
            CarryImportOutcome::Imported { rows: 6 }
        );
        fs::write(recovery_carry_path(&db_path), &carry_bytes).unwrap();
        fs::write(recovery_carry_armed_path(&db_path), &armed_bytes).unwrap();

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::AlreadyImported);
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM op_item"),
            3,
            "no duplicates"
        );
        assert!(!recovery_carry_path(&db_path).exists());
        assert!(!recovery_carry_pending(&db_path));

        // The marker also refuses a second import when only the marker was
        // left behind and the copy is already gone.
        fs::write(recovery_carry_armed_path(&db_path), &armed_bytes).unwrap();
        assert_eq!(
            db.import_pending_recovery_carry(),
            CarryImportOutcome::AlreadyImported
        );
        assert!(!recovery_carry_pending(&db_path));
    }

    #[test]
    fn starting_twice_after_a_keep_reset_changes_nothing_the_second_time() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let (db, first, first_import) = restart(db, &db_path);
        assert_eq!(first, PendingResetOutcome::WipedKeepingRecovery);
        assert_eq!(first_import, CarryImportOutcome::Imported { rows: 6 });
        // Work done after the start over must survive the next launch.
        add_real_project(&db, dir.path());
        let (db, second, second_import) = restart(db, &db_path);
        assert_eq!(second, PendingResetOutcome::NoReset);
        assert_eq!(second_import, CarryImportOutcome::NothingPending);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM scan_root"), 1);
    }

    /// The copy is the only complete Recovery once the data file is gone. A
    /// copy damaged before the launch (tampering, antivirus, a disk fault)
    /// erases nothing: the data file and its Recovery stay exactly as they were.
    #[test]
    fn a_copy_damaged_before_the_wipe_erases_nothing() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let project_dir = add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let garbage = b"this is not an encrypted database".repeat(64);
        fs::write(recovery_carry_path(&db_path), &garbage).unwrap();

        let (db, reset, import) = restart(Db::open(&db_path).unwrap(), &db_path);
        assert_eq!(reset, PendingResetOutcome::SkippedCarryUnusable);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(!start_over_pending(&db_path), "the request is withdrawn");
        assert!(!recovery_carry_pending(&db_path));
        assert!(
            !recovery_carry_path(&db_path).exists(),
            "the damaged copy is redundant"
        );
        // The list and the live journal are untouched.
        assert!(db
            .projects_list()
            .unwrap()
            .iter()
            .any(|project| project.path == project_dir.to_string_lossy()));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op WHERE target_node_id IS NOT NULL"
            ),
            2,
            "the live journal was never replaced"
        );
        // The next launch has nothing to do.
        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    #[test]
    fn a_copy_made_for_another_request_or_missing_rows_erases_nothing() {
        for tamper in ["other id", "missing row"] {
            let dir = tempdir().unwrap();
            let db_path = dir.path().join("inventory.sqlite3");
            let db = Db::open(&db_path).unwrap();
            let key = db.cipher_key.as_deref().unwrap().to_string();
            seed_journal(&db);
            db.start_over(StartOverMode::KeepRecovery, &journal_tables())
                .unwrap();
            drop(db);
            let carry = Connection::open(recovery_carry_path(&db_path)).unwrap();
            apply_cipher_key(&carry, &key).unwrap();
            let sql = if tamper == "other id" {
                "UPDATE carry_meta SET value = 'someone-else' WHERE key = 'carry_id'"
            } else {
                "DELETE FROM op_item WHERE id = 12"
            };
            carry.execute(sql, []).unwrap();
            drop(carry);

            let (db, reset, import) = restart(Db::open(&db_path).unwrap(), &db_path);
            assert_eq!(reset, PendingResetOutcome::SkippedCarryUnusable, "{tamper}");
            assert_eq!(import, CarryImportOutcome::NothingPending, "{tamper}");
            assert!(!start_over_pending(&db_path));
            assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3, "{tamper}");
        }
    }

    /// A copy another program holds open right now is not damaged: erase
    /// nothing, keep the request, and try again at the next launch.
    #[cfg(windows)]
    #[test]
    fn a_copy_that_cant_be_read_right_now_leaves_the_request_waiting() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let copy = fs::read(recovery_carry_path(&db_path)).unwrap();
        // No sharing at all: nothing else can open the copy.
        let holder = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(recovery_carry_path(&db_path))
            .unwrap();
        // Reported as the copy that can't be read, never as the data file.
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::CopyNotReadableYet
        );
        drop(holder);
        assert!(start_over_pending(&db_path), "the request keeps waiting");
        assert_eq!(fs::read(recovery_carry_path(&db_path)).unwrap(), copy);
        let db = Db::open(&db_path).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 6 });
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    #[test]
    fn a_copy_damaged_after_the_wipe_is_kept_for_the_next_launch() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let project_dir = add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let garbage = b"this is not an encrypted database".repeat(64);
        let (db, reset, import) = restart_with(db, &db_path, || {
            fs::write(recovery_carry_path(&db_path), &garbage).unwrap();
        });
        // The wipe itself went ahead: the copy passed its check before it.
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        let CarryImportOutcome::Failed { carry_path, error } = import else {
            panic!("a corrupted copy must not import: {import:?}");
        };
        assert_eq!(carry_path, recovery_carry_path(&db_path));
        assert!(!error.is_empty());
        // The copy and its marker stay for the next launch, untouched.
        assert_eq!(fs::read(recovery_carry_path(&db_path)).unwrap(), garbage);
        assert!(recovery_carry_pending(&db_path));
        assert!(
            !start_over_pending(&db_path),
            "the start over itself completed"
        );
        assert!(db
            .projects_list()
            .unwrap()
            .iter()
            .all(|project| project.path != project_dir.to_string_lossy()));
        assert!(!table_exists(&db, "op_item"), "nothing half-imported");

        // The next launch tries again, and fails the same way without harm.
        let (_db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert!(matches!(import, CarryImportOutcome::Failed { .. }));
        assert!(recovery_carry_pending(&db_path));
    }

    #[test]
    fn a_copy_that_failed_to_import_is_brought_back_by_a_later_launch() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        // Something unreadable right after the wipe (a damaged sector, an
        // antivirus lock) that is gone by a later launch.
        let good = fs::read(recovery_carry_path(&db_path)).unwrap();
        let (db, reset, import) = restart_with(db, &db_path, || {
            fs::write(recovery_carry_path(&db_path), b"unreadable for now").unwrap();
        });
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert!(matches!(import, CarryImportOutcome::Failed { .. }));
        assert!(recovery_carry_pending(&db_path));

        fs::write(recovery_carry_path(&db_path), &good).unwrap();
        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 6 });
        assert!(!recovery_carry_pending(&db_path));
        assert!(!recovery_carry_path(&db_path).exists());
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op"), 2);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM bk"), 1);
    }

    #[test]
    fn rows_written_while_the_copy_waits_are_never_mixed_with_the_saved_ones() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let good = fs::read(recovery_carry_path(&db_path)).unwrap();
        let (db, _reset, import) = restart_with(db, &db_path, || {
            fs::write(recovery_carry_path(&db_path), b"unreadable for now").unwrap();
        });
        assert!(matches!(import, CarryImportOutcome::Failed { .. }));

        // A writer that missed the "copy still waiting" check records a
        // backup in the fresh journal: it gets id 1, like a saved one.
        db.with_writer(|conn| {
            conn.execute_batch(JOURNAL)?;
            conn.execute("INSERT INTO bk(id, destination) VALUES (1, 'E:\\new')", [])?;
            Ok(())
        })
        .unwrap();
        fs::write(recovery_carry_path(&db_path), &good).unwrap();

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        let CarryImportOutcome::Failed { error, .. } = import else {
            panic!("saved rows must never be mixed with new ones: {import:?}");
        };
        assert!(error.contains("written after the start over"), "{error}");
        assert!(!error.contains("UNIQUE"), "{error}");
        // Nothing was imported, the new row is untouched, and the copy waits.
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op"), 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 0);
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM bk WHERE destination = 'E:\\new'"),
            1
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM bk"), 1);
        assert!(recovery_carry_pending(&db_path));
        assert_eq!(fs::read(recovery_carry_path(&db_path)).unwrap(), good);
    }

    #[test]
    fn a_copy_with_a_wrong_row_count_is_refused_as_a_whole() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let key = db.cipher_key.as_deref().unwrap().to_string();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        // Tamper with the copy after the wipe: one row goes missing.
        let (db, _reset, import) = restart_with(db, &db_path, || {
            let carry = Connection::open(recovery_carry_path(&db_path)).unwrap();
            apply_cipher_key(&carry, &key).unwrap();
            carry
                .execute("DELETE FROM op_item WHERE id = 12", [])
                .unwrap();
        });
        let CarryImportOutcome::Failed { error, .. } = import else {
            panic!("an incomplete copy must not import: {import:?}");
        };
        assert!(error.contains("incomplete"), "{error}");
        // One transaction: the tables before op_item were rolled back too.
        assert!(!table_exists(&db, "op"));
        assert!(recovery_carry_pending(&db_path));
    }

    #[test]
    fn keep_without_its_copy_erases_nothing() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        fs::remove_file(recovery_carry_path(&db_path)).unwrap();

        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::SkippedCarryMissing);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(!start_over_pending(&db_path));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM scan_root"), 1);
    }

    #[test]
    fn a_locked_database_leaves_the_request_waiting_for_the_next_launch() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        // Another program still holds the database open.
        let holder = Db::open(&db_path).unwrap();
        drop(db);
        let reset = apply_pending_reset_with_attempts(&db_path, 2);
        if cfg!(windows) {
            assert_eq!(reset, PendingResetOutcome::NotYetApplied);
            assert!(start_over_pending(&db_path), "the request keeps waiting");
            assert!(recovery_carry_path(&db_path).exists());
            assert_eq!(count(&holder, "SELECT COUNT(*) FROM op_item"), 3);
            drop(holder);
            let reset = apply_pending_reset_with_attempts(&db_path, 3);
            assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        } else {
            drop(holder);
        }
    }

    #[test]
    fn the_original_request_format_never_authorizes_a_reset() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        drop(db);
        fs::write(reset_sentinel_path(&db_path), b"reset-pending").unwrap();
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 3),
            PendingResetOutcome::NotYetApplied
        );
        let db = Db::open(&db_path).unwrap();
        assert!(table_exists(&db, "op_item"));
        assert!(reset_sentinel_path(&db_path).exists());
    }

    /// Previous versions of edited files name catalog rows in columns that
    /// can't be empty. Keep carries them with an id no catalog row has, and
    /// keeps the recorded path so they can be linked again.
    #[test]
    fn unlinked_columns_carry_an_id_no_catalog_row_has_and_keep_the_path() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        db.with_writer(|conn| {
            conn.execute_batch(
                "CREATE TABLE prev (
                   id INTEGER PRIMARY KEY,
                   node_id INTEGER NOT NULL,
                   project_id INTEGER NOT NULL,
                   path TEXT NOT NULL
                 );
                 INSERT INTO prev(id, node_id, project_id, path)
                   VALUES (1, 41, 7, 'C:\\proj\\a.md'), (2, 42, 7, 'C:\\proj\\b.md');",
            )?;
            Ok(())
        })
        .unwrap();
        let tables = vec![CarryTable {
            name: "prev".into(),
            filter: None,
            cleared_columns: vec![],
            unlinked_columns: vec!["node_id".into(), "project_id".into()],
        }];
        db.start_over(StartOverMode::KeepRecovery, &tables).unwrap();
        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 2 });
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM prev WHERE node_id = 0 AND project_id = 0"
            ),
            2
        );
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM prev WHERE id = 2 AND path = 'C:\\proj\\b.md'"
            ),
            1
        );
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM node WHERE id = 0"),
            0,
            "no catalog row ever has id 0"
        );
    }

    const ERASED_WITH_RECOVERY: [&str; 2] = ["edit-snapshots", "app-removal-backups"];

    /// Code Hangar's own folders next to the data file, a project file
    /// elsewhere and look-alikes that must never be touched.
    fn seed_data_folders(dir: &Path) -> PathBuf {
        let snapshots = dir.join("edit-snapshots").join("7-1");
        fs::create_dir_all(&snapshots).unwrap();
        fs::write(snapshots.join("a.md"), "previous version").unwrap();
        let removals = dir.join("app-removal-backups");
        fs::create_dir_all(removals.join("antigravity")).unwrap();
        fs::write(removals.join("removals.json"), "[]").unwrap();
        fs::write(removals.join("antigravity").join("storage.json"), "{}").unwrap();
        fs::create_dir_all(dir.join("edit-snapshots-other")).unwrap();
        fs::write(dir.join("edit-snapshots-other").join("keep.txt"), "x").unwrap();
        let project = dir.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("main.rs"), "fn main() {}").unwrap();
        project
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .filter(|name| name.contains(ERASED_FOLDER_MARK))
            .collect()
    }

    #[test]
    fn erase_recovery_also_erases_the_named_data_folders_and_nothing_else() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let project = seed_data_folders(dir.path());
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        assert_eq!(
            apply_pending_reset_inner(&db_path, 3, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::Erased
        );
        assert!(!dir.path().join("edit-snapshots").exists());
        assert!(!dir.path().join("app-removal-backups").exists());
        assert!(
            leftovers(dir.path()).is_empty(),
            "{:?}",
            leftovers(dir.path())
        );
        // Never project files, and never a folder that only looks similar.
        assert!(project.join("main.rs").exists());
        assert!(dir
            .path()
            .join("edit-snapshots-other")
            .join("keep.txt")
            .exists());
        assert!(!start_over_pending(&db_path));
    }

    #[test]
    fn keep_recovery_leaves_the_named_data_folders_as_they_are() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        assert_eq!(
            apply_pending_reset_inner(&db_path, 3, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::WipedKeepingRecovery
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("edit-snapshots").join("7-1").join("a.md")).unwrap(),
            "previous version"
        );
        assert!(dir
            .path()
            .join("app-removal-backups")
            .join("removals.json")
            .exists());
        assert!(dir
            .path()
            .join("app-removal-backups")
            .join("antigravity")
            .join("storage.json")
            .exists());
    }

    #[test]
    fn a_legacy_name_only_aside_is_left_for_manual_cleanup() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        drop(Db::open(&db_path).unwrap());
        let aside = dir.path().join("edit-snapshots.erased-abc");
        fs::create_dir_all(aside.join("1")).unwrap();
        fs::write(aside.join("1").join("a.md"), "old").unwrap();
        // Not set aside by Code Hangar: an empty id, or another name.
        let bare = dir.path().join("edit-snapshots.erased-");
        fs::create_dir_all(&bare).unwrap();
        let other = dir.path().join("my-notes.erased-abc");
        fs::create_dir_all(&other).unwrap();
        // The live folder, created after the erase, is never touched.
        let live = dir.path().join("edit-snapshots");
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("new.md"), "new").unwrap();

        assert_eq!(
            apply_pending_reset_inner(&db_path, 3, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert!(
            aside.join("1").join("a.md").exists(),
            "an aside name without Code Hangar's v2 exact-object proof is not deletion authority"
        );
        assert!(bare.exists());
        assert!(other.exists());
        assert!(live.join("new.md").exists());
    }

    #[test]
    fn a_file_or_a_bad_name_is_never_erased_as_a_folder() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        // A plain file under a listed name is not Code Hangar's folder.
        fs::write(dir.path().join("edit-snapshots"), "a file").unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        db.start_over(StartOverMode::EraseRecovery, &[]).unwrap();
        drop(db);
        assert_eq!(
            apply_pending_reset_inner(&db_path, 3, &["edit-snapshots", "..", "project/..", ""]),
            PendingResetOutcome::Erased
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("edit-snapshots")).unwrap(),
            "a file"
        );
        assert!(project.exists());
        assert!(dir.path().exists());
    }

    fn live_request_marker(db: &Db) -> String {
        db.with_read_conn(|conn| {
            Ok(conn.query_row(
                "SELECT value FROM setting WHERE key = ?1",
                [WAITING_REQUEST_SETTING],
                |row| row.get(0),
            )?)
        })
        .unwrap()
    }

    /// A second start over never replaces the one that waits: the request,
    /// its copy and the live marker stay exactly as they were.
    #[test]
    fn a_second_start_over_is_refused_while_one_waits() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let request = fs::read(reset_sentinel_path(&db_path)).unwrap();
        let copy = fs::read(recovery_carry_path(&db_path)).unwrap();
        let marker = live_request_marker(&db);
        for mode in [StartOverMode::KeepRecovery, StartOverMode::EraseRecovery] {
            let refused = db.start_over(mode, &journal_tables()).unwrap_err();
            assert_eq!(refused.to_string(), START_OVER_ALREADY_WAITING);
            assert_eq!(fs::read(reset_sentinel_path(&db_path)).unwrap(), request);
            assert_eq!(fs::read(recovery_carry_path(&db_path)).unwrap(), copy);
            assert_eq!(live_request_marker(&db), marker);
        }
        // Cancel still works, and then a new start over is accepted.
        assert!(matches!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::Cancelled { .. }
        ));
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        assert!(start_over_pending(&db_path));
    }

    /// Arming copies the request when it can't rename it. If the request then
    /// can't be removed (another program holds it), the wipe still counts as
    /// armed: no launch wipes again, and none claims nothing was erased.
    #[cfg(windows)]
    #[test]
    fn a_request_that_cant_be_removed_after_arming_is_never_applied_twice() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        // Readable, but can't be renamed or deleted while this is open.
        let holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(reset_sentinel_path(&db_path))
            .unwrap();
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::WipedKeepingRecovery
        );
        assert!(recovery_carry_armed_path(&db_path).exists());
        let db = Db::open(&db_path).unwrap();
        assert_eq!(
            db.import_pending_recovery_carry(),
            CarryImportOutcome::Imported { rows: 6 }
        );
        // The request is still held, so its marker stays with it.
        assert!(start_over_pending(&db_path));
        assert!(recovery_carry_pending(&db_path));
        add_real_project(&db, dir.path());

        // Another launch while it is still held: nothing is wiped.
        drop(db);
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NoReset
        );
        drop(holder);
        let (db, reset, import) = restart(Db::open(&db_path).unwrap(), &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::AlreadyImported);
        assert!(!start_over_pending(&db_path));
        assert!(!recovery_carry_pending(&db_path));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM scan_root"),
            1,
            "work done after the start over survives"
        );
    }

    /// An occupied arm name is detected before the wipe. Once the obstruction
    /// is removed, the same authenticated request still completes normally.
    #[test]
    fn an_occupied_arm_name_blocks_before_wipe_and_finishes_later() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        // A folder where the marker goes: neither renaming nor writing works.
        let armed = recovery_carry_armed_path(&db_path);
        fs::create_dir_all(&armed).unwrap();
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        assert!(start_over_pending(&db_path), "the request stays");
        assert!(recovery_carry_path(&db_path).exists(), "the copy stays");
        assert!(
            db_path.exists(),
            "the data file is preserved until arming is possible"
        );

        fs::remove_dir(&armed).unwrap();
        let (db, reset, import) = restart(Db::open(&db_path).unwrap(), &db_path);
        assert_eq!(reset, PendingResetOutcome::WipedKeepingRecovery);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 6 });
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert!(!start_over_pending(&db_path));
        assert!(!recovery_carry_pending(&db_path));
    }

    /// A legacy Keep marker has no current request id and grants no authority.
    #[cfg(windows)]
    #[test]
    fn a_request_without_an_id_never_authorizes_a_wipe() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        fs::write(
            reset_sentinel_path(&db_path),
            format!("{REQUEST_HEADER}\n{KEEP_LINE}\n"),
        )
        .unwrap();
        assert_eq!(
            apply_pending_reset_with_attempts(&db_path, 2),
            PendingResetOutcome::NotYetApplied
        );
        let db = Db::open(&db_path).unwrap();
        assert!(start_over_pending(&db_path));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    /// "Erase Recovery too" when a folder can't be set aside and its exact
    /// proof can't be saved either: no later launch would know what to
    /// delete there, so the launch names the folder as not retried instead of
    /// promising a later erase, and later launches never touch it.
    #[cfg(windows)]
    #[test]
    fn a_folder_whose_exact_proof_cant_be_saved_is_reported_as_not_retried() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        let snapshots = dir.path().join("edit-snapshots");
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let held_copy = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(snapshots.join("7-1").join("a.md"))
            .unwrap();
        // CREATE_NEW cannot create the proof: a folder already occupies its
        // exact marker path. No partial or legacy marker is overwritten.
        let blocked = erase_pending_marker(&snapshots);
        fs::create_dir_all(&blocked).unwrap();

        let outcome = apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY);
        assert_eq!(
            outcome,
            PendingResetOutcome::ErasedLeavingFolders {
                still_on_disk: Vec::new(),
                not_retried: vec![snapshots.clone()],
            }
        );
        assert!(!start_over_pending(&db_path));
        assert!(!dir.path().join("app-removal-backups").exists());
        assert!(erase_pending_marker(&snapshots).is_dir());
        drop(held_copy);
        fs::remove_dir(&blocked).unwrap();
        assert_eq!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert!(
            snapshots.join("7-1").join("a.md").exists(),
            "nothing a list doesn't name is ever deleted"
        );
    }

    /// "Erase Recovery too" while a file inside its folders is held open: a
    /// folder is never deleted in place as a whole. What was inside at the
    /// wipe is listed and deleted at a later launch, anything written after
    /// the wipe is never touched, and the launch never reports a full erase
    /// while any of it is still on disk.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_cant_be_set_aside_is_erased_later_and_never_reported_as_erased() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        let snapshots = dir.path().join("edit-snapshots");
        let removals = dir.path().join("app-removal-backups");
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let held_copy = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(snapshots.join("7-1").join("a.md"))
            .unwrap();
        let held_list = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(removals.join("removals.json"))
            .unwrap();

        let outcome = apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY);
        assert_eq!(
            outcome,
            PendingResetOutcome::ErasedLeavingFolders {
                still_on_disk: vec![
                    "edit-snapshots".to_string(),
                    "app-removal-backups".to_string()
                ],
                not_retried: Vec::new(),
            }
        );
        assert!(!start_over_pending(&db_path));
        // Everything that could go went; the held entries wait on the list.
        assert!(!removals.join("antigravity").exists());
        assert!(snapshots.join("7-1").join("a.md").exists());
        assert!(is_erase_pending(&removals, "removals.json"));
        assert!(is_erase_pending(&snapshots, "7-1"));
        assert!(!is_erase_pending(&snapshots, "9-2"));

        // After the restart, new saved copies land in the same folders.
        fs::create_dir_all(snapshots.join("9-2")).unwrap();
        fs::write(snapshots.join("9-2").join("b.md"), "new version").unwrap();
        drop(held_list);
        // A new list replaces the erased one: it is current data, not erased.
        fs::write(removals.join("removals.json"), "[{\"new\":true}]").unwrap();
        assert!(!is_erase_pending(&removals, "removals.json"));
        drop(held_copy);

        assert_eq!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert!(!snapshots.join("7-1").exists(), "the erased copy is gone");
        assert_eq!(
            fs::read_to_string(snapshots.join("9-2").join("b.md")).unwrap(),
            "new version"
        );
        assert_eq!(
            fs::read_to_string(removals.join("removals.json")).unwrap(),
            "[{\"new\":true}]"
        );
        assert!(!erase_pending_marker(&snapshots).exists());
        assert!(!erase_pending_marker(&removals).exists());
        assert!(
            leftovers(dir.path()).is_empty(),
            "{:?}",
            leftovers(dir.path())
        );
    }

    /// A directory name recorded at the wipe is not authority over a new
    /// directory that later occupies that name. Native identity, rather than
    /// path text or directory timestamps, decides what can be removed.
    #[cfg(windows)]
    #[test]
    fn a_same_name_replacement_directory_is_never_deleted_by_a_pending_proof() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;

        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        let snapshots = dir.path().join("edit-snapshots");
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(snapshots.join("7-1").join("a.md"))
            .unwrap();
        assert!(matches!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::ErasedLeavingFolders { .. }
        ));
        assert!(erase_pending_marker(&snapshots).exists());
        drop(held);

        let displaced = snapshots.join("original-moved-elsewhere");
        fs::rename(snapshots.join("7-1"), &displaced).unwrap();
        fs::create_dir_all(snapshots.join("7-1")).unwrap();
        fs::write(snapshots.join("7-1").join("new.md"), "new directory").unwrap();

        assert_eq!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert_eq!(
            fs::read_to_string(snapshots.join("7-1").join("new.md")).unwrap(),
            "new directory"
        );
        assert!(
            displaced.join("a.md").exists(),
            "cleanup never chases an original object after another process moves it"
        );
        assert!(!erase_pending_marker(&snapshots).exists());
    }

    /// The same guarantee applies to the live folder itself: a manifest for an
    /// older native directory identity is retired without traversing a new one.
    #[cfg(windows)]
    #[test]
    fn a_same_name_replacement_root_is_never_traversed_or_deleted() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;

        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        let snapshots = dir.path().join("edit-snapshots");
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(snapshots.join("7-1").join("a.md"))
            .unwrap();
        let _ = apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY);
        assert!(erase_pending_marker(&snapshots).exists());
        drop(held);

        let original = dir.path().join("edit-snapshots-original");
        fs::rename(&snapshots, &original).unwrap();
        fs::create_dir_all(snapshots.join("7-1")).unwrap();
        fs::write(snapshots.join("7-1").join("a.md"), "new root").unwrap();

        assert_eq!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert_eq!(
            fs::read_to_string(snapshots.join("7-1").join("a.md")).unwrap(),
            "new root"
        );
        assert!(original.join("7-1").join("a.md").exists());
        assert!(!erase_pending_marker(&snapshots).exists());
    }

    /// A syntactically valid v2 document with a changed checksum is not a
    /// cleanup capability. The original data and the marker both remain.
    #[cfg(windows)]
    #[test]
    fn a_tampered_pending_manifest_authorizes_no_deletion() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;

        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_data_folders(dir.path());
        let snapshots = dir.path().join("edit-snapshots");
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        drop(db);
        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(snapshots.join("7-1").join("a.md"))
            .unwrap();
        let _ = apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY);
        let marker = erase_pending_marker(&snapshots);
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        document["checksum"] = serde_json::Value::String("0".repeat(64));
        fs::write(&marker, serde_json::to_vec(&document).unwrap()).unwrap();
        drop(held);

        assert_eq!(
            apply_pending_reset_inner(&db_path, 2, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        assert!(snapshots.join("7-1").join("a.md").exists());
        assert!(
            marker.exists(),
            "tampered proof remains visible for manual cleanup"
        );
        assert!(is_erase_pending(&snapshots, "7-1"));
    }

    /// A previous release's name-only pending list remains visible but cannot
    /// delete even an object with the listed name.
    #[test]
    fn a_legacy_name_only_pending_marker_authorizes_no_deletion() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("edit-snapshots");
        fs::create_dir_all(folder.join("7-1")).unwrap();
        fs::write(folder.join("7-1").join("keep.md"), "keep").unwrap();
        let marker = erase_pending_marker(&folder);
        fs::write(&marker, b"7-1\n").unwrap();

        purge_pending_entries(&folder);

        assert!(folder.join("7-1").join("keep.md").exists());
        assert!(marker.exists());
        assert!(is_erase_pending(&folder, "7-1"));
    }

    #[test]
    fn an_absent_pending_manifest_does_not_hide_current_data() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("app-removal-backups");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("removals.json"), "[]").unwrap();

        assert!(!erase_pending_marker(&folder).exists());
        assert!(!is_erase_pending(&folder, "removals.json"));
    }

    /// An adjacent aside proof is useful only while its checksum and exact
    /// object identities remain intact.
    #[test]
    fn a_tampered_aside_manifest_authorizes_no_tree_deletion() {
        let dir = tempdir().unwrap();
        let aside = dir.path().join("edit-snapshots.erased-proof-test");
        fs::create_dir_all(aside.join("1")).unwrap();
        fs::write(aside.join("1").join("a.md"), "old").unwrap();
        let marker = erased_folder_proof(&aside);
        let identity = capture_root_identity(&aside).unwrap();
        capture_and_write(&aside, &marker, ErasePurpose::AsideTree, identity).unwrap();
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        document["checksum"] = serde_json::Value::String("f".repeat(64));
        fs::write(&marker, serde_json::to_vec(&document).unwrap()).unwrap();

        purge_erased_folders(
            dir.path().join("inventory.sqlite3").as_path(),
            &["edit-snapshots"],
        );

        assert!(aside.join("1").join("a.md").exists());
        assert!(marker.exists());
    }

    /// The exact rename compares the handle against the identity captured for
    /// the wipe. A replacement installed in the race window is not moved.
    #[cfg(windows)]
    #[test]
    fn exact_aside_rename_refuses_a_same_name_replacement() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("edit-snapshots");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("old.md"), "old").unwrap();
        let expected = capture_root_identity(&source).unwrap();
        let original = dir.path().join("original-moved");
        fs::rename(&source, &original).unwrap();
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("new.md"), "new").unwrap();
        let aside = dir.path().join("edit-snapshots.erased-race-test");

        assert!(exact_erase::rename_directory_exact_no_replace(&source, &aside, expected).is_err());
        assert!(source.join("new.md").exists());
        assert!(original.join("old.md").exists());
        assert!(!aside.exists());
    }

    /// A second link makes a file ineligible for a deletion proof, so cleanup
    /// cannot remove one pathname while another may represent user data.
    #[cfg(windows)]
    #[test]
    fn hard_linked_files_are_never_admitted_to_an_erase_manifest() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("edit-snapshots");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old.md");
        let other = dir.path().join("outside-link.md");
        fs::write(&file, "shared").unwrap();
        fs::hard_link(&file, &other).unwrap();
        let marker = erase_pending_marker(&folder);
        let identity = capture_root_identity(&folder).unwrap();

        assert!(
            capture_and_write(&folder, &marker, ErasePurpose::PendingEntries, identity).is_err()
        );
        assert!(!marker.exists());
        assert!(file.exists());
        assert!(other.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_hard_link_added_to_a_manifest_invalidates_it_before_cleanup() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("edit-snapshots");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old.md");
        fs::write(&file, "old").unwrap();
        let marker = erase_pending_marker(&folder);
        let identity = capture_root_identity(&folder).unwrap();
        capture_and_write(&folder, &marker, ErasePurpose::PendingEntries, identity).unwrap();
        let second_name = dir.path().join("manifest-second-name.json");
        fs::hard_link(&marker, &second_name).unwrap();

        purge_pending_entries(&folder);

        assert!(file.exists());
        assert!(marker.exists());
        assert!(second_name.exists());
    }

    #[cfg(windows)]
    #[test]
    fn named_streams_never_enter_or_extend_exact_erase_authority() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("edit-snapshots");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old.md");
        fs::write(&file, "old").unwrap();
        let marker = erase_pending_marker(&folder);
        let identity = capture_root_identity(&folder).unwrap();

        let payload_stream = with_suffix(&file, ":private-data");
        fs::write(&payload_stream, "hidden").unwrap();
        assert!(
            capture_and_write(&folder, &marker, ErasePurpose::PendingEntries, identity).is_err()
        );
        assert!(!marker.exists());
        assert_eq!(fs::read_to_string(&payload_stream).unwrap(), "hidden");
        fs::remove_file(&payload_stream).unwrap();

        capture_and_write(&folder, &marker, ErasePurpose::PendingEntries, identity).unwrap();
        fs::write(&payload_stream, "added later").unwrap();
        purge_pending_entries(&folder);
        assert!(file.exists());
        assert!(marker.exists());
        assert_eq!(fs::read_to_string(&payload_stream).unwrap(), "added later");
    }

    #[cfg(windows)]
    #[test]
    fn a_named_stream_added_to_the_manifest_refuses_cleanup_before_payload_deletion() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("edit-snapshots");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old.md");
        fs::write(&file, "old").unwrap();
        let marker = erase_pending_marker(&folder);
        let identity = capture_root_identity(&folder).unwrap();
        capture_and_write(&folder, &marker, ErasePurpose::PendingEntries, identity).unwrap();
        let marker_stream = with_suffix(&marker, ":unexpected");
        fs::write(&marker_stream, "hidden").unwrap();

        purge_pending_entries(&folder);

        assert!(file.exists());
        assert!(marker.exists());
        assert_eq!(fs::read_to_string(&marker_stream).unwrap(), "hidden");
    }

    fn waiting_marker_count(db: &Db) -> i64 {
        count(
            db,
            "SELECT COUNT(*) FROM setting WHERE key = 'start_over.waiting_request'",
        )
    }

    #[test]
    fn cancelling_a_kept_recovery_start_over_withdraws_it_and_its_copy() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        let project_dir = add_real_project(&db, dir.path());
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        assert_eq!(
            pending_start_over(&db_path),
            PendingStartOver::Waiting {
                keep_recovery: Some(true)
            }
        );
        assert_eq!(waiting_marker_count(&db), 1);

        assert_eq!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::Cancelled {
                kept_recovery: true,
                recovery_copy_removed: true
            }
        );
        assert!(!start_over_pending(&db_path));
        assert_eq!(pending_start_over(&db_path), PendingStartOver::None);
        assert!(!recovery_carry_path(&db_path).exists());
        assert_eq!(waiting_marker_count(&db), 0);
        // A second cancel finds nothing to withdraw.
        assert_eq!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::NothingWaiting
        );

        // The next launch erases nothing: the list and Recovery are as they were.
        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::NothingPending);
        assert!(db
            .projects_list()
            .unwrap()
            .iter()
            .any(|project| project.path == project_dir.to_string_lossy()));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM op WHERE target_node_id IS NOT NULL"
            ),
            2,
            "the live journal was never replaced"
        );
    }

    #[test]
    fn cancelling_an_erase_start_over_keeps_everything_and_its_folders() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        add_real_project(&db, dir.path());
        seed_journal(&db);
        seed_data_folders(dir.path());
        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        assert_eq!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::Cancelled {
                kept_recovery: false,
                recovery_copy_removed: false
            }
        );
        drop(db);
        assert_eq!(
            apply_pending_reset_inner(&db_path, 3, &ERASED_WITH_RECOVERY),
            PendingResetOutcome::NoReset
        );
        let db = Db::open(&db_path).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM scan_root"), 1);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
        assert!(dir
            .path()
            .join("edit-snapshots")
            .join("7-1")
            .join("a.md")
            .exists());
        assert!(dir
            .path()
            .join("app-removal-backups")
            .join("removals.json")
            .exists());
    }

    #[test]
    fn cancel_is_refused_when_the_open_file_is_not_the_one_the_request_came_from() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        drop(db);
        // A launch deleted the data file but stopped before it could finish:
        // the request still waits, and the open file is a fresh one.
        wipe_database_files(&db_path).unwrap();
        let fresh = Db::open(&db_path).unwrap();
        let request = fs::read(reset_sentinel_path(&db_path)).unwrap();
        let refused = fresh.cancel_pending_start_over().unwrap_err().to_string();
        assert!(refused.contains("already erased"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        assert_eq!(fs::read(reset_sentinel_path(&db_path)).unwrap(), request);
        assert!(recovery_carry_path(&db_path).exists());

        // The same file under a different request id: can't confirm.
        fresh
            .with_writer(|conn| {
                conn.execute(
                    "INSERT INTO setting(key, value) VALUES(?1, 'someone-else')",
                    [WAITING_REQUEST_SETTING],
                )?;
                Ok(())
            })
            .unwrap();
        let refused = fresh.cancel_pending_start_over().unwrap_err().to_string();
        assert!(refused.contains("can't confirm"), "{refused}");
        assert_eq!(fs::read(reset_sentinel_path(&db_path)).unwrap(), request);

        // A request written by an earlier version has no id at all.
        fs::write(reset_sentinel_path(&db_path), b"reset-pending").unwrap();
        let refused = fresh.cancel_pending_start_over().unwrap_err().to_string();
        assert!(refused.contains("can't read"), "{refused}");
        assert!(start_over_pending(&db_path));
    }

    #[test]
    fn cancelling_an_erase_never_touches_an_earlier_copy_still_waiting() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        seed_journal(&db);
        db.start_over(StartOverMode::KeepRecovery, &journal_tables())
            .unwrap();
        let good = fs::read(recovery_carry_path(&db_path)).unwrap();
        let (db, _reset, import) = restart_with(db, &db_path, || {
            fs::write(recovery_carry_path(&db_path), b"unreadable for now").unwrap();
        });
        assert!(matches!(import, CarryImportOutcome::Failed { .. }));

        db.start_over(StartOverMode::EraseRecovery, &journal_tables())
            .unwrap();
        assert_eq!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::Cancelled {
                kept_recovery: false,
                recovery_copy_removed: false
            }
        );
        // The earlier copy still waits, untouched, and comes back later.
        assert!(recovery_carry_pending(&db_path));
        fs::write(recovery_carry_path(&db_path), &good).unwrap();
        let (db, reset, import) = restart(db, &db_path);
        assert_eq!(reset, PendingResetOutcome::NoReset);
        assert_eq!(import, CarryImportOutcome::Imported { rows: 6 });
        assert_eq!(count(&db, "SELECT COUNT(*) FROM op_item"), 3);
    }

    #[test]
    fn an_in_memory_database_has_nothing_to_cancel() {
        let db = Db::open_memory().unwrap();
        assert_eq!(
            db.cancel_pending_start_over().unwrap(),
            StartOverCancelOutcome::NothingWaiting
        );
    }

    #[test]
    fn has_any_table_sees_only_tables_that_exist() {
        let db = Db::open_memory().unwrap();
        assert!(!db.has_any_table(&["op", "op_item"]).unwrap());
        assert!(db.has_any_table(&["op", "setting"]).unwrap());
        seed_journal(&db);
        assert!(db.has_any_table(&["op"]).unwrap());
    }

    #[test]
    fn copy_names_are_checked_before_anything_is_written() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("inventory.sqlite3");
        let db = Db::open(&db_path).unwrap();
        for bad in ["op; DROP TABLE node", "sqlite_master", "carry_meta", ""] {
            let tables = vec![CarryTable {
                name: bad.to_string(),
                filter: None,
                cleared_columns: vec![],
                unlinked_columns: vec![],
            }];
            assert!(db.start_over(StartOverMode::KeepRecovery, &tables).is_err());
            assert!(!start_over_pending(&db_path), "{bad:?} must not schedule");
            assert!(!recovery_carry_path(&db_path).exists());
        }
    }
}
