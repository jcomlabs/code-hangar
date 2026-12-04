use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const MAX_PENDING_REQUESTS: usize = 64;
const MAX_INBOX_FILE_BYTES: u64 = 64 * 1024;
const MAX_INBOX_REQUEST_AGE_MS: u64 = 10 * 60 * 1_000;
const MAX_INBOX_CLOCK_SKEW_MS: u64 = 60 * 1_000;
const SHARED_INSTANCE_MUTEX: &str = "Local\\JCOMLabs.CodeHangar.Desktop.SingleInstance.v1";
/// Set by `restart_app` on the instance it spawns: the PID of the instance that is
/// about to exit.
pub const RESTART_AFTER_PID_ENV: &str = "CODEHANGAR_RESTART_AFTER_PID";

/// Reads the restart hand-off and removes it from this process's environment,
/// so nothing this instance starts (a terminal, an AI app, a later restart's
/// own hand-off aside) inherits a PID meant only for this start. Called once,
/// first thing in `main`, while the process still has a single thread.
pub fn take_restart_after_pid() -> Option<std::ffi::OsString> {
    let value = std::env::var_os(RESTART_AFTER_PID_ENV);
    if value.is_some() {
        std::env::remove_var(RESTART_AFTER_PID_ENV);
    }
    value
}
/// How long a restarted instance waits for the old one to be completely gone.
const RESTART_WAIT_FOR_OLD_INSTANCE: std::time::Duration = std::time::Duration::from_secs(30);
static INBOX_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Serialize, Deserialize)]
struct DiskRequest {
    paths: Vec<String>,
    #[serde(default)]
    activate: bool,
    #[serde(default)]
    created_at_unix_ms: u64,
}

pub struct ShellOpenInbox {
    pending: Mutex<VecDeque<String>>,
    storage: Option<hangar_api::PinnedLocalDirectory>,
}

impl ShellOpenInbox {
    pub fn new(data_dir: &Path) -> Result<Self, String> {
        let storage =
            hangar_api::prepare_private_storage_directory(&data_dir.join("shell-open-inbox"))?;
        Ok(Self {
            pending: Mutex::new(VecDeque::new()),
            storage: Some(storage),
        })
    }

    pub fn push_many(&self, paths: impl IntoIterator<Item = String>) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        for path in paths {
            if pending.len() >= MAX_PENDING_REQUESTS {
                break;
            }
            if !pending.iter().any(|existing| same_path(existing, &path)) {
                pending.push_back(path);
            }
        }
    }

    pub fn take_pending(&self) -> Vec<String> {
        self.pending
            .lock()
            .map(|mut pending| pending.drain(..).collect())
            .unwrap_or_default()
    }

    fn read_disk_requests(&self) -> (Vec<String>, bool) {
        let Some(storage) = self.storage.as_ref() else {
            return (Vec::new(), false);
        };
        read_disk_requests(storage)
    }
}

#[cfg(test)]
impl Default for ShellOpenInbox {
    fn default() -> Self {
        Self {
            pending: Mutex::new(VecDeque::new()),
            storage: None,
        }
    }
}

fn same_path(left: &str, right: &str) -> bool {
    let left_text = left.replace('\\', "/");
    let right_text = right.replace('\\', "/");
    if left_text == right_text {
        return true;
    }
    let Ok(left_identity) = hangar_fs::validate_local_content_path(Path::new(left)) else {
        return false;
    };
    let Ok(right_identity) = hangar_fs::validate_local_content_path(Path::new(right)) else {
        return false;
    };
    left_identity.volume_id.is_some()
        && left_identity.volume_id == right_identity.volume_id
        && left_identity.inode_key.is_some()
        && left_identity.inode_key == right_identity.inode_key
}

/// Why an argument can't be opened, in the words of the native notice.
pub const REFUSED_NETWORK: &str =
    "Code Hangar opens files on this PC's own drives, not on network paths or mapped network drives.";
pub const REFUSED_WEB_ADDRESS: &str =
    "Code Hangar opens files and folders on this PC, not web addresses.";
pub const REFUSED_PARENT: &str = "Code Hangar won't open a location that contains \"..\".";

/// What one command-line argument turned out to be.
#[derive(Debug, PartialEq, Eq)]
enum ArgumentClass {
    /// A flag such as `--background`, or something that is not a location:
    /// never opened, never reported.
    Flag,
    Path(String),
    Refused(&'static str),
}

/// Positional local paths passed by Explorer, a file association or a
/// terminal, plus the first reason an argument was refused (a network path,
/// a web address or a `..` location), so the person hears why nothing opened
/// instead of seeing nothing at all. A relative path is resolved against the
/// folder the command ran in. The API boundary validates every path again.
pub fn paths_from_process_args() -> (Vec<String>, Option<&'static str>) {
    let current_dir = std::env::current_dir().ok();
    classify_arguments(std::env::args_os().skip(1), current_dir.as_deref())
}

fn classify_arguments(
    arguments: impl IntoIterator<Item = OsString>,
    current_dir: Option<&std::path::Path>,
) -> (Vec<String>, Option<&'static str>) {
    let mut paths = Vec::new();
    let mut refusal = None;
    for argument in arguments {
        match classify_argument(argument, current_dir) {
            ArgumentClass::Flag => {}
            ArgumentClass::Path(path) => {
                if paths.len() < 32 {
                    paths.push(path);
                }
            }
            ArgumentClass::Refused(reason) => {
                refusal.get_or_insert(reason);
            }
        }
    }
    (paths, refusal)
}

fn classify_argument(argument: OsString, current_dir: Option<&std::path::Path>) -> ArgumentClass {
    let text = argument.to_string_lossy().trim().to_string();
    if text.is_empty() || text.starts_with('-') {
        return ArgumentClass::Flag;
    }
    // `\\?\C:\Notes\a.md` is a local long path, passed by some launchers and
    // scripts: read it as `C:\Notes\a.md`. `\\?\UNC\...` stays a network path.
    let text = match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 2
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':' =>
        {
            rest.to_string()
        }
        _ => text,
    };
    if text.contains("://") {
        return ArgumentClass::Refused(REFUSED_WEB_ADDRESS);
    }
    if text.starts_with(r"\\") || text.starts_with("//") {
        return ArgumentClass::Refused(REFUSED_NETWORK);
    }
    let path = PathBuf::from(&text);
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return ArgumentClass::Refused(REFUSED_PARENT);
    }
    let absolute = if path.is_absolute() {
        path
    } else {
        // A path typed in a terminal (`code-hangar notes\plan.md`) is relative
        // to the folder the command ran in. A drive-relative spelling such as
        // `C:notes.md` or a rooted `\notes.md` is ambiguous: ignore it.
        match current_dir {
            Some(folder) if !text.contains(':') && !text.starts_with(['\\', '/']) => {
                folder.join(&path)
            }
            _ => return ArgumentClass::Flag,
        }
    };
    match valid_argument_path(absolute.into_os_string()) {
        Some(path) => ArgumentClass::Path(path),
        None => ArgumentClass::Refused(REFUSED_NETWORK),
    }
}

pub fn background_start_requested() -> bool {
    std::env::args_os()
        .skip(1)
        .any(|argument| argument == "--background")
}

pub fn should_activate_existing_instance(background_requested: bool, has_paths: bool) -> bool {
    !background_requested || has_paths
}

fn valid_argument_path(argument: OsString) -> Option<String> {
    let path = PathBuf::from(&argument);
    let text = path.to_string_lossy().to_string();
    // This parser runs before the hardened API boundary. Keep it purely
    // lexical: probing `exists()` here would already touch a UNC/mapped drive.
    if text.contains("://")
        || text.starts_with(r"\\")
        || text.starts_with("//")
        || !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
        || !argument_uses_local_windows_drive(&path)
    {
        return None;
    }
    Some(text)
}

#[cfg(windows)]
fn argument_uses_local_windows_drive(path: &std::path::Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' || !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    let root = format!("{}:\\", bytes[0] as char)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    (unsafe { GetDriveTypeW(root.as_ptr()) }) != DRIVE_REMOTE
}

#[cfg(not(windows))]
fn argument_uses_local_windows_drive(_path: &std::path::Path) -> bool {
    true
}

fn app_data_dir_from_environment() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("local.codehangar.desktop"))
}

fn prepare_secondary_inbox() -> Result<hangar_api::PinnedLocalDirectory, String> {
    let app_data = app_data_dir_from_environment().ok_or_else(|| {
        "Windows didn't tell Code Hangar where its app data folder is, so the file couldn't be passed on.".to_string()
    })?;
    // The private app-storage boundary classifies the drive before its first
    // path probe, then removes unrelated local principals before an inbox
    // request containing absolute paths can be written.
    let app_data_guard = hangar_api::prepare_private_storage_root(&app_data)?;
    hangar_api::prepare_private_storage_directory(&app_data_guard.path().join("shell-open-inbox"))
}

fn write_disk_request(paths: Vec<String>, activate: bool) -> Result<(), String> {
    if paths.is_empty() && !activate {
        return Ok(());
    }
    let storage = prepare_secondary_inbox()?;
    storage.verify()?;
    let body = serde_json::to_vec(&DiskRequest {
        paths,
        activate,
        created_at_unix_ms: unix_time_ms(),
    })
    .map_err(|err| {
        format!("Code Hangar couldn't pass the file to the copy that's already open ({err}).")
    })?;
    let protected = hangar_security::protect_local_bytes(&body).map_err(|err| {
        format!("Code Hangar couldn't pass the file to the copy that's already open ({err}).")
    })?;
    write_verified_request(&storage, &protected)
}

fn write_verified_request(
    storage: &hangar_api::PinnedLocalDirectory,
    protected: &[u8],
) -> Result<(), String> {
    for _ in 0..32 {
        storage.verify()?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let counter = INBOX_NONCE.fetch_add(1, Ordering::Relaxed);
        let stem = format!("request-{}-{nonce}-{counter}", std::process::id());
        let temporary = storage.path().join(format!("{stem}.tmp"));
        let destination = storage.path().join(format!("{stem}.json"));
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const DELETE: u32 = 0x0001_0000;
            const READ_CONTROL: u32 = 0x0002_0000;
            const WRITE_DAC: u32 = 0x0004_0000;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const GENERIC_READ: u32 = 0x8000_0000;
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            // No other process can change or replace this exact temporary file
            // while its bytes are written, flushed, promoted and read back.
            // DELETE is needed so both promotion and error cleanup operate on
            // this same CREATE_NEW object rather than resolving its name again.
            options
                .access_mode(
                    GENERIC_READ
                        | GENERIC_WRITE
                        | FILE_READ_ATTRIBUTES
                        | DELETE
                        | READ_CONTROL
                        | WRITE_DAC,
                )
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Code Hangar couldn't pass the file to the copy that's already open ({error})."
                ))
            }
        };
        if let Err(error) = hangar_fs::apply_current_user_private_dacl(&file, false) {
            let _ = delete_owned_request(&file, &temporary);
            return Err(format!(
                "Code Hangar couldn't make the local request private ({error})."
            ));
        }
        let initial_facts = match require_owned_request_handle(&file) {
            Ok(facts) => facts,
            Err(error) => {
                let _ = delete_owned_request(&file, &temporary);
                return Err(format!(
                    "Code Hangar couldn't secure the local request file ({error})."
                ));
            }
        };
        let written = file
            .write_all(protected)
            .and_then(|()| file.sync_all())
            .and_then(|()| file.seek(SeekFrom::Start(0)).map(|_| ()))
            .and_then(|()| {
                let mut reread = Vec::with_capacity(protected.len());
                file.read_to_end(&mut reread)?;
                if reread == protected {
                    Ok(())
                } else {
                    Err(std::io::Error::other("shell request verification failed"))
                }
            });
        if let Err(error) = written {
            let _ = delete_owned_request(&file, &temporary);
            return Err(format!(
                "Code Hangar couldn't pass the file to the copy that's already open ({error})."
            ));
        }
        let written_facts = match require_owned_request_handle(&file) {
            Ok(facts)
                if facts.same_object(initial_facts) && facts.bytes == protected.len() as u64 =>
            {
                facts
            }
            Ok(_) => {
                let _ = delete_owned_request(&file, &temporary);
                return Err(
                    "Code Hangar couldn't verify the exact local request file. Nothing was passed on."
                        .to_string(),
                );
            }
            Err(error) => {
                let _ = delete_owned_request(&file, &temporary);
                return Err(format!(
                    "Code Hangar couldn't verify the exact local request file ({error})."
                ));
            }
        };
        storage.verify()?;
        if let Err(error) =
            rename_owned_request_exact_no_replace(&file, &temporary, &destination, written_facts)
        {
            let _ = delete_owned_request(&file, &temporary);
            return Err(format!(
                "Code Hangar couldn't pass the file to the copy that's already open ({error})."
            ));
        }
        storage.sync()?;
        storage.verify()?;
        if require_owned_request_handle(&file).is_err() {
            let _ = delete_owned_request(&file, &destination);
            return Err(
                "Code Hangar couldn't verify the promoted local request. Nothing was passed on."
                    .to_string(),
            );
        }
        file.seek(SeekFrom::Start(0)).map_err(|error| {
            format!(
                "Code Hangar couldn't verify the request for the copy that's already open ({error})."
            )
        })?;
        let mut verified = Vec::with_capacity(protected.len());
        if let Err(error) = file.read_to_end(&mut verified) {
            let _ = delete_owned_request(&file, &destination);
            return Err(format!(
                "Code Hangar couldn't verify the request for the copy that's already open ({error})."
            ));
        }
        if verified != protected {
            let _ = delete_owned_request(&file, &destination);
            return Err(
                "Code Hangar couldn't verify the request for the copy that's already open."
                    .to_string(),
            );
        }
        return Ok(());
    }
    Err(
        "Code Hangar couldn't reserve a safe local inbox entry. Try opening the file again."
            .to_string(),
    )
}

fn read_disk_requests(storage: &hangar_api::PinnedLocalDirectory) -> (Vec<String>, bool) {
    if storage.verify().is_err() {
        return (Vec::new(), false);
    }
    let Ok(entries) = std::fs::read_dir(storage.path()) else {
        return (Vec::new(), false);
    };
    // Non-request leftovers must not consume the bounded request budget. This
    // also prevents an abandoned `.tmp` file from starving valid JSON behind it.
    let mut request_files = Vec::with_capacity(MAX_PENDING_REQUESTS);
    for entry in entries.flatten() {
        let entry_path = entry.path();
        let Some(file_name) = entry_path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if is_request_file_name(file_name) && request_files.len() < MAX_PENDING_REQUESTS {
            // Keep the exact object open before sorting or parsing. The handle
            // denies writers and delete/rename sharing, verifies nlink == 1 and
            // is the object later promoted to a one-shot processing name.
            if let Ok(opened) = open_owned_request(&entry_path) {
                request_files.push(opened);
            }
        } else if is_owned_inbox_artifact_name(file_name) {
            // A crash may leave a complete temporary write or claimed request.
            // It is eligible for cleanup only when the exact held object is old
            // and decrypts to our bounded request schema. An unrelated same-name
            // file is left untouched.
            if let Ok(mut opened) = open_owned_request(&entry_path) {
                if owned_request_handle_is_stale(&opened.file)
                    && decode_owned_disk_request(&mut opened.file).is_ok()
                {
                    let _ = delete_owned_request(&opened.file, &opened.path);
                }
            }
        }
    }
    request_files.sort_by(|left, right| left.path.file_name().cmp(&right.path.file_name()));

    let mut paths = Vec::new();
    let mut activate = false;
    for mut opened in request_files {
        if storage.verify().is_err() {
            break;
        }
        // Prove the bytes belong to Code Hangar before either moving or deleting
        // the object. DPAPI unprotect plus the strict bounded schema is the
        // ownership proof for an entry found under an otherwise mutable name.
        let Ok(request) = decode_owned_disk_request(&mut opened.file) else {
            continue;
        };
        // Claim before reading. Even if final cleanup is blocked by antivirus,
        // the original `.json` name is gone and the one-shot request cannot be
        // replayed on every 250 ms poll.
        let Some(file_name) = opened.path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let claim_path = opened.path.with_file_name(format!(
            "{file_name}.processing-{}-{}",
            std::process::id(),
            unix_time_ms()
        ));
        if rename_owned_request_exact_no_replace(
            &opened.file,
            &opened.path,
            &claim_path,
            opened.facts,
        )
        .is_err()
        {
            continue;
        }
        opened.path = claim_path;
        let _ = storage.sync();
        if disk_request_is_fresh(request.created_at_unix_ms, unix_time_ms()) {
            paths.extend(request.paths.into_iter().take(32));
            activate |= request.activate;
        }
        // Delete the same object that was authenticated and claimed. A path
        // swap cannot redirect this cleanup to a replacement.
        let _ = delete_owned_request(&opened.file, &opened.path);
    }
    (paths, activate)
}

struct OpenedInboxArtifact {
    path: PathBuf,
    file: std::fs::File,
    facts: OwnedRequestFacts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnedRequestFacts {
    volume: u64,
    file_id: u64,
    bytes: u64,
}

impl OwnedRequestFacts {
    fn same_object(self, other: Self) -> bool {
        self.volume == other.volume && self.file_id == other.file_id
    }
}

fn decode_owned_disk_request(file: &mut std::fs::File) -> std::io::Result<DiskRequest> {
    let before = require_owned_request_handle(file)?;
    file.seek(SeekFrom::Start(0))?;
    let mut protected = Vec::with_capacity(before.bytes as usize);
    file.take(MAX_INBOX_FILE_BYTES + 1)
        .read_to_end(&mut protected)?;
    file.seek(SeekFrom::Start(0))?;
    let after = require_owned_request_handle(file)?;
    if !after.same_object(before)
        || after.bytes != before.bytes
        || protected.len() as u64 != before.bytes
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the exact shell request changed while it was read",
        ));
    }
    let body = hangar_security::unprotect_local_bytes(&protected).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the shell request is not an authenticated local request",
        )
    })?;
    serde_json::from_slice::<DiskRequest>(&body).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the shell request does not match the owned request schema",
        )
    })
}

fn owned_request_handle_is_stale(file: &std::fs::File) -> bool {
    file.metadata()
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age.as_millis() as u64 > MAX_INBOX_REQUEST_AGE_MS)
}

#[cfg(windows)]
fn open_owned_request(path: &Path) -> std::io::Result<OpenedInboxArtifact> {
    use std::os::windows::fs::OpenOptionsExt;

    const DELETE: u32 = 0x0001_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const GENERIC_READ: u32 = 0x8000_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    let expected = hangar_fs::validate_local_content_path(path)?;
    if expected.is_reparse || expected.inaccessible {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request is not a direct local file",
        ));
    }
    if expected.link_count != Some(1) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request has another hardlink",
        ));
    }
    let mut options = std::fs::OpenOptions::new();
    options
        .access_mode(GENERIC_READ | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE)
        // Deny every new writer and delete/rename handle while this exact
        // candidate is authenticated, claimed and disposed.
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    let file = options.open(path)?;
    let facts = require_owned_request_handle(&file)?;
    if expected.volume_id.as_deref() != Some(facts.volume.to_string().as_str())
        || expected.inode_key.as_deref() != Some(facts.file_id.to_string().as_str())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request changed while it was opened",
        ));
    }
    Ok(OpenedInboxArtifact {
        path: path.to_path_buf(),
        file,
        facts,
    })
}

#[cfg(not(windows))]
fn open_owned_request(path: &Path) -> std::io::Result<OpenedInboxArtifact> {
    let file = hangar_fs::open_local_file_no_recall(path)?;
    let facts = require_owned_request_handle(&file)?;
    Ok(OpenedInboxArtifact {
        path: path.to_path_buf(),
        file,
        facts,
    })
}

#[cfg(windows)]
fn require_owned_request_handle(file: &std::fs::File) -> std::io::Result<OwnedRequestFacts> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT,
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a valid handle and `info` is a correctly sized
    // writable structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let bytes = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || info.nNumberOfLinks != 1
        || bytes > MAX_INBOX_FILE_BYTES
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request is not a single direct bounded local file",
        ));
    }
    Ok(OwnedRequestFacts {
        volume: info.dwVolumeSerialNumber as u64,
        file_id: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        bytes,
    })
}

#[cfg(unix)]
fn require_owned_request_handle(file: &std::fs::File) -> std::io::Result<OwnedRequestFacts> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > MAX_INBOX_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request is not a single bounded local file",
        ));
    }
    Ok(OwnedRequestFacts {
        volume: metadata.dev(),
        file_id: metadata.ino(),
        bytes: metadata.len(),
    })
}

#[cfg(not(any(unix, windows)))]
fn require_owned_request_handle(file: &std::fs::File) -> std::io::Result<OwnedRequestFacts> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_INBOX_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request is not a bounded local file",
        ));
    }
    Ok(OwnedRequestFacts {
        volume: 0,
        file_id: 0,
        bytes: metadata.len(),
    })
}

#[cfg(windows)]
fn rename_owned_request_exact_no_replace(
    file: &std::fs::File,
    _source: &Path,
    destination: &Path,
    expected: OwnedRequestFacts,
) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, FileRenameInfoEx, SetFileInformationByHandle, FILE_RENAME_INFO,
    };

    let current = require_owned_request_handle(file)?;
    if !current.same_object(expected) || current.bytes != expected.bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the exact shell request changed before promotion",
        ));
    }
    let wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > u32::MAX as usize / 2 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid shell request destination",
        ));
    }
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    let buffer_len = std::mem::size_of::<FILE_RENAME_INFO>()
        + byte_len.saturating_sub(std::mem::size_of::<u16>());
    let words = buffer_len.div_ceil(std::mem::size_of::<usize>());
    let mut storage = vec![0_usize; words];
    let info = storage.as_mut_ptr() as *mut FILE_RENAME_INFO;
    unsafe {
        (*info).Anonymous.Flags = 0;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = byte_len as u32;
        std::ptr::copy_nonoverlapping(wide.as_ptr(), (*info).FileName.as_mut_ptr(), wide.len());
    }
    let handle = file.as_raw_handle() as _;
    // FileRenameInfoEx with zero flags and the legacy ReplaceIfExists=false
    // fallback both make destination occupancy a hard failure.
    if unsafe {
        SetFileInformationByHandle(handle, FileRenameInfoEx, info.cast(), buffer_len as u32)
    } == 0
    {
        unsafe {
            (*info).Anonymous.ReplaceIfExists = false;
        }
        if unsafe {
            SetFileInformationByHandle(handle, FileRenameInfo, info.cast(), buffer_len as u32)
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    let after = require_owned_request_handle(file)?;
    if !after.same_object(expected) || after.bytes != expected.bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the exact shell request changed during promotion",
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn rename_owned_request_exact_no_replace(
    file: &std::fs::File,
    source: &Path,
    destination: &Path,
    expected: OwnedRequestFacts,
) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let current = require_owned_request_handle(file)?;
    if !current.same_object(expected) || current.bytes != expected.bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the exact shell request changed before promotion",
        ));
    }
    // hard_link is an atomic no-replace name creation. Validate that the link
    // points to the already held source before removing the old name.
    std::fs::hard_link(source, destination)?;
    let promoted = std::fs::symlink_metadata(destination)?;
    let source_now = std::fs::symlink_metadata(source)?;
    let promoted_matches = promoted.is_file()
        && promoted.dev() == expected.volume
        && promoted.ino() == expected.file_id
        && promoted.len() == expected.bytes;
    let source_matches = source_now.is_file()
        && source_now.dev() == expected.volume
        && source_now.ino() == expected.file_id
        && source_now.len() == expected.bytes;
    if !promoted_matches || !source_matches {
        let _ = std::fs::remove_file(destination);
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request destination did not bind to the held object",
        ));
    }
    if let Err(error) = std::fs::remove_file(source) {
        let _ = std::fs::remove_file(destination);
        return Err(error);
    }
    let after = require_owned_request_handle(file)?;
    if !after.same_object(expected) || after.bytes != expected.bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request changed during promotion",
        ));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn rename_owned_request_exact_no_replace(
    file: &std::fs::File,
    source: &Path,
    destination: &Path,
    expected: OwnedRequestFacts,
) -> std::io::Result<()> {
    let current = require_owned_request_handle(file)?;
    if !current.same_object(expected)
        || current.bytes != expected.bytes
        || std::fs::symlink_metadata(destination).is_ok()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the shell request could not be promoted without replacement",
        ));
    }
    std::fs::rename(source, destination)
}

#[cfg(windows)]
fn delete_owned_request(file: &std::fs::File, _path: &Path) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };

    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the handle was opened with DELETE access and `disposition` is a
    // fixed-size input structure valid for FileDispositionInfo.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn delete_owned_request(_file: &std::fs::File, path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

fn unix_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

fn disk_request_is_fresh(created_at_unix_ms: u64, now_unix_ms: u64) -> bool {
    created_at_unix_ms > 0
        && created_at_unix_ms <= now_unix_ms.saturating_add(MAX_INBOX_CLOCK_SKEW_MS)
        && now_unix_ms.saturating_sub(created_at_unix_ms) <= MAX_INBOX_REQUEST_AGE_MS
}

fn is_owned_inbox_artifact_name(name: &str) -> bool {
    (name.ends_with(".tmp") || name.contains(".json.processing-"))
        && request_stem_is_owned(name.split('.').next().unwrap_or_default())
}

fn is_request_file_name(name: &str) -> bool {
    name.strip_suffix(".json")
        .is_some_and(request_stem_is_owned)
}

fn request_stem_is_owned(stem: &str) -> bool {
    let mut parts = stem.split('-');
    parts.next() == Some("request")
        && parts.next().is_some_and(|part| part.parse::<u32>().is_ok())
        && parts
            .next()
            .is_some_and(|part| part.parse::<u128>().is_ok())
        && parts.next().is_some_and(|part| part.parse::<u64>().is_ok())
        && parts.next().is_none()
}

fn edition_instance_mutex() -> &'static str {
    if cfg!(feature = "agent_automation") {
        "Local\\JCOMLabs.CodeHangar.Desktop.Edition.Connector.v1"
    } else {
        "Local\\JCOMLabs.CodeHangar.Desktop.Edition.Local.v1"
    }
}

#[cfg(windows)]
pub fn become_primary_or_forward(
    paths: Vec<String>,
    activate_existing: bool,
    restart_after: Option<std::ffi::OsString>,
) -> Result<bool, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let mutex_name = wide(SHARED_INSTANCE_MUTEX);
    let restart_handoff = restart_after.is_some();
    if let Some(pid) = restart_after.as_deref().and_then(restart_pid_to_wait_for) {
        // The single-instance lease (a named mutex) is released while Windows is
        // still tearing the old process down, before its file handles and mapped
        // views of the data file are gone. Wait on the process itself, which is
        // signalled only once it has fully ended, so a waiting start over finds the
        // data file free. A PID that is gone, reused or not ours is never waited on.
        wait_for_old_instance_to_end(pid, RESTART_WAIT_FOR_OLD_INSTANCE);
    }

    for attempt in 0..=100 {
        // SAFETY: the name is a valid, NUL-terminated UTF-16 buffer and the security
        // attributes pointer is intentionally null (current-user local namespace).
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            return Err("Windows didn't let Code Hangar check whether it's already running. Try opening it again.".to_string());
        }
        // GetLastError must be read immediately after CreateMutexW.
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if !already_running {
            let edition_name = wide(edition_instance_mutex());
            let edition_handle =
                unsafe { CreateMutexW(std::ptr::null(), 0, edition_name.as_ptr()) };
            if edition_handle.is_null() {
                unsafe {
                    CloseHandle(handle);
                }
                return Err("Windows didn't let Code Hangar check whether it's already running. Try opening it again.".to_string());
            }
            let edition_already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if edition_already_running {
                unsafe {
                    CloseHandle(edition_handle);
                    CloseHandle(handle);
                }
                return Err(
                    "Code Hangar is already starting. Wait a moment, then open it again."
                        .to_string(),
                );
            }
            // Keep the mutex for the lifetime of the process. `HANDLE` is a raw
            // value rather than an RAII owner, so leaving this scope does not close
            // either the shared-catalog or edition lease; Windows releases both
            // when the process exits.
            return Ok(true);
        }

        // This process did not create the named mutex, so it does not own the
        // single-instance lease. Close only its local reference before either
        // retrying a deliberate restart hand-off or forwarding to the owner.
        unsafe {
            CloseHandle(handle);
        }
        if restart_handoff && attempt < 100 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }

        let edition_name = wide(edition_instance_mutex());
        let edition_probe = unsafe { CreateMutexW(std::ptr::null(), 0, edition_name.as_ptr()) };
        if edition_probe.is_null() {
            return Err("Code Hangar couldn't check the copy that's already running. Close it from its icon near the clock, then try again.".to_string());
        }
        let same_edition = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        unsafe {
            CloseHandle(edition_probe);
        }
        if !same_edition && paths.is_empty() {
            if activate_existing {
                show_other_edition_notice();
            }
            return Ok(false);
        }
        // A path request is edition-neutral and may safely open in the other
        // installed edition. Plain launches never raise the wrong edition: they
        // receive the explicit switch notice above instead.
        write_disk_request(paths, activate_existing)?;
        return Ok(false);
    }

    Err("Code Hangar couldn't finish restarting because the old window didn't close in time. Open Code Hangar again.".to_string())
}

/// The PID a restart hand-off names, when it is a real, other process.
#[cfg(windows)]
fn restart_pid_to_wait_for(value: &std::ffi::OsStr) -> Option<u32> {
    let pid = value.to_str()?.trim().parse::<u32>().ok()?;
    (pid != 0 && pid != std::process::id()).then_some(pid)
}

/// Whether a running process's image is this same program. Only then can the
/// PID be the instance that restarted this one rather than a reused PID.
#[cfg(windows)]
fn is_same_program_image(image: &Path, own_exe: &Path) -> bool {
    match (image.file_name(), own_exe.file_name()) {
        (Some(image), Some(own)) => image
            .to_string_lossy()
            .eq_ignore_ascii_case(&own.to_string_lossy()),
        _ => false,
    }
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum OldInstanceWait {
    /// No process with that PID could be opened: it has already ended.
    NotRunning,
    /// The PID belongs to another program (reused PID): not waited on.
    NotOurs,
    Ended,
    /// Still running after the timeout; the start over's own retry and its
    /// "hasn't happened yet" notice remain the fallback.
    TimedOut,
}

#[cfg(windows)]
fn wait_for_old_instance_to_end(pid: u32, timeout: std::time::Duration) -> OldInstanceWait {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful OpenProcess and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    let Ok(own_exe) = std::env::current_exe() else {
        return OldInstanceWait::NotOurs;
    };
    // SAFETY: plain Win32 call; a null result means no such process (or no access).
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) };
    if raw.is_null() {
        return OldInstanceWait::NotRunning;
    }
    let process = Process(raw);
    let mut image = vec![0_u16; 32_768];
    let mut image_len = image.len() as u32;
    // SAFETY: the buffer and its length describe valid, writable memory.
    let queried =
        unsafe { QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut image_len) };
    if queried == 0 || image_len == 0 || image_len as usize >= image.len() {
        return OldInstanceWait::NotOurs;
    }
    image.truncate(image_len as usize);
    let image = PathBuf::from(OsString::from_wide(&image));
    if !is_same_program_image(&image, &own_exe) {
        return OldInstanceWait::NotOurs;
    }
    let millis = u32::try_from(timeout.as_millis())
        .unwrap_or(u32::MAX - 1)
        .min(u32::MAX - 1);
    // SAFETY: the handle carries SYNCHRONIZE access and stays open for the wait.
    if unsafe { WaitForSingleObject(process.0, millis) } == WAIT_OBJECT_0 {
        OldInstanceWait::Ended
    } else {
        OldInstanceWait::TimedOut
    }
}

#[cfg(not(windows))]
pub fn become_primary_or_forward(
    _paths: Vec<String>,
    _activate_existing: bool,
    _restart_after: Option<std::ffi::OsString>,
) -> Result<bool, String> {
    Ok(true)
}

#[cfg(windows)]
fn show_other_edition_notice() {
    // "Exit Code Hangar" must match the tray menu item in resident.rs. No window exists yet,
    // so this one has no owner; it opens on top and in front (`native_question::tell`).
    hangar_api::native_question::tell(
        "Close the other Code Hangar first",
        "Another version of Code Hangar is already open and using your project list. Right-click its icon near the clock, choose Exit Code Hangar, then open this one again. Nothing will be lost.",
        false,
    );
}

/// Release builds have no console, so a start-up failure that is only
/// printed leaves the person with nothing: the app simply doesn't appear.
/// Show the same sentence in a plain Windows message instead.
#[cfg(windows)]
pub fn show_startup_error(detail: &str) {
    hangar_api::native_question::tell("Code Hangar didn't start", detail, true);
}

#[cfg(not(windows))]
pub fn show_startup_error(_detail: &str) {}

/// Tell the person, in a plain Windows message, why a location they asked to
/// open was not opened (a network path, a web address or a `..` location).
#[cfg(windows)]
pub fn show_open_refused(reason: &str) {
    // Owned by the main window when it is open (`native_question::tell`).
    hangar_api::native_question::tell("Code Hangar can't open this location", reason, false);
}

#[cfg(not(windows))]
pub fn show_open_refused(_reason: &str) {}

/// Only a request that queued at least one path needs the frontend.
fn should_notify_frontend(paths: &[String]) -> bool {
    !paths.is_empty()
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn initialize_primary(app: tauri::AppHandle, initial_paths: Vec<String>) {
    use tauri::{Emitter, Manager};

    let inbox = app.state::<ShellOpenInbox>();
    inbox.push_many(initial_paths);
    let (initial_disk_paths, initial_activate) = inbox.read_disk_requests();
    inbox.push_many(initial_disk_paths);
    if initial_activate {
        crate::resident::show_main_window(&app);
    }

    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let (paths, activate) = app.state::<ShellOpenInbox>().read_disk_requests();
        if paths.is_empty() && !activate {
            continue;
        }
        let notify = should_notify_frontend(&paths);
        app.state::<ShellOpenInbox>().push_many(paths);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            crate::resident::show_main_window(&handle);
            // The event contains no path. The frontend explicitly drains the managed
            // queue through a Tauri command, keeping path data off the event bus.
            // A plain relaunch only raises the window: telling the frontend then
            // would supersede an open that is still in progress with nothing.
            if notify {
                let _ = handle.emit("shell-open-available", ());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three Windows notices return at once in a test run (a real one would wait for a
    /// click and hang the run).
    #[cfg(windows)]
    #[test]
    fn a_test_never_opens_a_windows_notice() {
        show_other_edition_notice();
        show_startup_error("Never shown.");
        show_open_refused("Never shown.");
        assert!(hangar_api::native_question::questions_forbidden());
    }

    #[test]
    fn inbox_deduplicates_exact_spelling_but_preserves_unproved_case_variants() {
        let inbox = ShellOpenInbox::default();
        inbox.push_many([
            r"C:\Work\Project\README.md".to_string(),
            "C:/Work/Project/README.md".to_string(),
            "c:/work/project/readme.md".to_string(),
        ]);
        assert_eq!(
            inbox.take_pending(),
            vec![r"C:\Work\Project\README.md", "c:/work/project/readme.md"]
        );
    }

    #[test]
    fn non_path_arguments_are_ignored() {
        assert_eq!(valid_argument_path(OsString::from("--inspect")), None);
        assert_eq!(
            valid_argument_path(OsString::from("codehangar://project/readme.md")),
            None
        );
        assert_eq!(
            valid_argument_path(OsString::from(r"\\server\share\README.md")),
            None
        );
        assert_eq!(
            valid_argument_path(OsString::from("//server/share/README.md")),
            None
        );
    }

    #[test]
    fn only_a_request_with_paths_notifies_the_frontend() {
        assert!(!should_notify_frontend(&[]));
        assert!(should_notify_frontend(&[r"C:\Notes\a.md".to_string()]));
    }

    #[test]
    fn arguments_are_classified_with_a_plain_reason() {
        let cwd = std::env::temp_dir();
        let class = |value: &str| classify_argument(OsString::from(value), Some(&cwd));
        assert_eq!(class("--background"), ArgumentClass::Flag);
        assert_eq!(class("-inspect"), ArgumentClass::Flag);
        assert_eq!(class("   "), ArgumentClass::Flag);
        assert_eq!(
            class("https://example.com/readme.md"),
            ArgumentClass::Refused(REFUSED_WEB_ADDRESS)
        );
        assert_eq!(
            class(r"\\server\share\README.md"),
            ArgumentClass::Refused(REFUSED_NETWORK)
        );
        assert_eq!(
            class("//server/share/README.md"),
            ArgumentClass::Refused(REFUSED_NETWORK)
        );
        assert_eq!(
            class("notes/../secret.md"),
            ArgumentClass::Refused(REFUSED_PARENT)
        );
        assert_eq!(class("C:notes.md"), ArgumentClass::Flag);
        if cfg!(windows) {
            assert_eq!(
                class(r"C:\Notes\..\secret.md"),
                ArgumentClass::Refused(REFUSED_PARENT)
            );
            assert_eq!(
                class(r"C:\Notes\a.md"),
                ArgumentClass::Path(r"C:\Notes\a.md".to_string())
            );
            // A local long path is local, not a network path.
            assert_eq!(
                class(r"\\?\C:\Notes\a.md"),
                ArgumentClass::Path(r"C:\Notes\a.md".to_string())
            );
            assert_eq!(
                class(r"\\?\C:\Notes\..\secret.md"),
                ArgumentClass::Refused(REFUSED_PARENT)
            );
        }
        assert_eq!(
            class(r"\\?\UNC\server\share\a.md"),
            ArgumentClass::Refused(REFUSED_NETWORK)
        );
        assert_eq!(
            class(r"\\.\C:\Notes\a.md"),
            ArgumentClass::Refused(REFUSED_NETWORK)
        );
    }

    #[test]
    fn a_relative_path_is_resolved_against_the_folder_the_command_ran_in() {
        let cwd = std::env::temp_dir();
        match classify_argument(OsString::from(r"notes\plan.md"), Some(&cwd)) {
            ArgumentClass::Path(path) => {
                assert_eq!(PathBuf::from(path), cwd.join(r"notes\plan.md"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            classify_argument(OsString::from("plan.md"), None),
            ArgumentClass::Flag
        );
        let (paths, refusal) = classify_arguments(
            [
                OsString::from("--background"),
                OsString::from("plan.md"),
                OsString::from("https://example.com"),
                OsString::from(r"\\nas\docs\a.md"),
            ],
            Some(&cwd),
        );
        assert_eq!(
            paths,
            vec![cwd.join("plan.md").to_string_lossy().into_owned()]
        );
        assert_eq!(
            refusal,
            Some(REFUSED_WEB_ADDRESS),
            "the first reason is kept"
        );
    }

    #[test]
    fn background_handoff_stays_quiet_unless_it_carries_a_path() {
        assert!(!should_activate_existing_instance(true, false));
        assert!(should_activate_existing_instance(true, true));
        assert!(should_activate_existing_instance(false, false));
    }

    #[test]
    fn disk_requests_are_bounded_by_age_and_clock_skew() {
        let now = 2_000_000_u64;
        assert!(disk_request_is_fresh(now, now));
        assert!(disk_request_is_fresh(
            now.saturating_sub(MAX_INBOX_REQUEST_AGE_MS),
            now
        ));
        assert!(!disk_request_is_fresh(
            now.saturating_sub(MAX_INBOX_REQUEST_AGE_MS + 1),
            now
        ));
        assert!(disk_request_is_fresh(now + MAX_INBOX_CLOCK_SKEW_MS, now));
        assert!(!disk_request_is_fresh(
            now + MAX_INBOX_CLOCK_SKEW_MS + 1,
            now
        ));
        assert!(!disk_request_is_fresh(0, now));
    }

    #[test]
    fn inbox_cleanup_recognizes_only_owned_temporary_names() {
        assert!(is_owned_inbox_artifact_name("request-1-2-3.tmp"));
        assert!(is_owned_inbox_artifact_name(
            "request-1-2-3.json.processing-3-4"
        ));
        assert!(!is_owned_inbox_artifact_name("unrelated.tmp"));
        assert!(!is_owned_inbox_artifact_name("request-not-ours.txt"));
        assert!(!is_owned_inbox_artifact_name("request-1-2.tmp"));
        assert!(is_request_file_name("request-1-2-3.json"));
        assert!(!is_request_file_name("unrelated.json"));
    }

    #[cfg(windows)]
    #[test]
    fn disk_inbox_persists_reads_and_deletes_the_exact_claimed_file() {
        let root = tempfile::tempdir().unwrap();
        let app_data = hangar_api::prepare_local_storage_directory(
            &root.path().join("local.codehangar.desktop"),
        )
        .unwrap();
        let storage =
            hangar_api::prepare_local_storage_directory(&app_data.path().join("shell-open-inbox"))
                .unwrap();
        let body = serde_json::to_vec(&DiskRequest {
            paths: vec![r"C:\Work\README.md".to_string()],
            activate: true,
            created_at_unix_ms: unix_time_ms(),
        })
        .unwrap();
        let protected = hangar_security::protect_local_bytes(&body).unwrap();

        write_verified_request(&storage, &protected).unwrap();
        assert_eq!(std::fs::read_dir(storage.path()).unwrap().count(), 1);
        let (paths, activate) = read_disk_requests(&storage);
        assert_eq!(paths, vec![r"C:\Work\README.md"]);
        assert!(activate);
        assert_eq!(std::fs::read_dir(storage.path()).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn disk_inbox_preserves_an_invalid_same_name_file() {
        let root = tempfile::tempdir().unwrap();
        let app_data = hangar_api::prepare_local_storage_directory(
            &root.path().join("local.codehangar.desktop"),
        )
        .unwrap();
        let storage =
            hangar_api::prepare_local_storage_directory(&app_data.path().join("shell-open-inbox"))
                .unwrap();
        let candidate = storage.path().join("request-1-2-3.json");
        std::fs::write(&candidate, b"unrelated same-name bytes").unwrap();

        let (paths, activate) = read_disk_requests(&storage);

        assert!(paths.is_empty());
        assert!(!activate);
        assert_eq!(
            std::fs::read(&candidate).unwrap(),
            b"unrelated same-name bytes"
        );
    }

    #[cfg(windows)]
    #[test]
    fn disk_inbox_rejects_a_hardlinked_request_without_touching_either_name() {
        let root = tempfile::tempdir().unwrap();
        let app_data = hangar_api::prepare_local_storage_directory(
            &root.path().join("local.codehangar.desktop"),
        )
        .unwrap();
        let storage =
            hangar_api::prepare_local_storage_directory(&app_data.path().join("shell-open-inbox"))
                .unwrap();
        let body = serde_json::to_vec(&DiskRequest {
            paths: vec![r"C:\Work\README.md".to_string()],
            activate: true,
            created_at_unix_ms: unix_time_ms(),
        })
        .unwrap();
        let protected = hangar_security::protect_local_bytes(&body).unwrap();
        let victim = root.path().join("victim.bin");
        let request = storage.path().join("request-1-2-3.json");
        std::fs::write(&victim, &protected).unwrap();
        std::fs::hard_link(&victim, &request).unwrap();

        let (paths, activate) = read_disk_requests(&storage);

        assert!(paths.is_empty());
        assert!(!activate);
        assert_eq!(std::fs::read(&victim).unwrap(), protected);
        assert!(request.exists());
        assert!(victim.exists());
    }

    #[cfg(windows)]
    #[test]
    fn exact_request_promotion_never_replaces_an_occupied_destination() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("request-1-2-3.tmp");
        let destination = root.path().join("request-1-2-3.json");
        std::fs::write(&source, b"source request").unwrap();
        std::fs::write(&destination, b"existing destination").unwrap();
        let opened = open_owned_request(&source).unwrap();

        assert!(rename_owned_request_exact_no_replace(
            &opened.file,
            &opened.path,
            &destination,
            opened.facts,
        )
        .is_err());
        drop(opened);

        assert_eq!(std::fs::read(&source).unwrap(), b"source request");
        assert_eq!(
            std::fs::read(&destination).unwrap(),
            b"existing destination"
        );
    }

    #[cfg(windows)]
    #[test]
    fn opened_request_cannot_be_swapped_before_exact_claim() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("request-1-2-3.json");
        let replacement = root.path().join("replacement.bin");
        let claimed = root.path().join("request-1-2-3.json.processing-1-2");
        std::fs::write(&source, b"owned request").unwrap();
        std::fs::write(&replacement, b"replacement").unwrap();
        let opened = open_owned_request(&source).unwrap();

        assert!(std::fs::rename(&source, root.path().join("moved.bin")).is_err());
        assert!(std::fs::rename(&replacement, &source).is_err());
        rename_owned_request_exact_no_replace(&opened.file, &opened.path, &claimed, opened.facts)
            .unwrap();
        drop(opened);

        assert!(!source.exists());
        assert_eq!(std::fs::read(&claimed).unwrap(), b"owned request");
        assert_eq!(std::fs::read(&replacement).unwrap(), b"replacement");
    }

    #[test]
    fn editions_use_distinct_probe_leases_behind_the_shared_catalog_lease() {
        assert_ne!(edition_instance_mutex(), SHARED_INSTANCE_MUTEX);
        if cfg!(feature = "agent_automation") {
            assert!(edition_instance_mutex().contains("Connector"));
        } else {
            assert!(edition_instance_mutex().contains("Local"));
        }
    }

    #[test]
    fn the_restart_hand_off_is_read_once_and_never_inherited() {
        std::env::set_var(RESTART_AFTER_PID_ENV, "4242");
        assert_eq!(
            take_restart_after_pid(),
            Some(std::ffi::OsString::from("4242"))
        );
        // Gone from this process's environment, so no child process inherits it.
        assert_eq!(std::env::var_os(RESTART_AFTER_PID_ENV), None);
        assert_eq!(take_restart_after_pid(), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_restart_hand_off_waits_only_for_a_real_other_pid() {
        use std::ffi::OsStr;
        assert_eq!(restart_pid_to_wait_for(OsStr::new("4242")), Some(4242));
        assert_eq!(restart_pid_to_wait_for(OsStr::new(" 4242 ")), Some(4242));
        assert_eq!(restart_pid_to_wait_for(OsStr::new("")), None);
        assert_eq!(restart_pid_to_wait_for(OsStr::new("0")), None);
        assert_eq!(restart_pid_to_wait_for(OsStr::new("-7")), None);
        assert_eq!(restart_pid_to_wait_for(OsStr::new("not a pid")), None);
        let own = std::process::id().to_string();
        assert_eq!(restart_pid_to_wait_for(OsStr::new(&own)), None);
    }

    #[cfg(windows)]
    #[test]
    fn only_the_same_program_image_counts_as_the_old_instance() {
        let own = Path::new(r"C:\Program Files\Code Hangar\code-hangar-desktop.exe");
        assert!(is_same_program_image(
            Path::new(r"C:\Program Files\Code Hangar\CODE-HANGAR-DESKTOP.EXE"),
            own
        ));
        assert!(!is_same_program_image(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            own
        ));
        assert!(!is_same_program_image(
            Path::new(r"C:\Tools\code-hangar-helper.exe"),
            own
        ));
        assert!(!is_same_program_image(Path::new(""), own));
    }

    #[cfg(windows)]
    #[test]
    fn a_pid_that_is_gone_is_not_waited_on() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no_such_test_for_the_restart_hand_off"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        drop(child); // closes the last handle, so the PID no longer opens
        let started = std::time::Instant::now();
        let outcome = wait_for_old_instance_to_end(pid, std::time::Duration::from_secs(20));
        assert!(
            matches!(
                outcome,
                OldInstanceWait::NotRunning | OldInstanceWait::NotOurs
            ),
            "{outcome:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[cfg(windows)]
    #[test]
    fn a_reused_pid_of_another_program_is_not_waited_on() {
        // A different program that keeps running until its input closes.
        let mut other = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "set /p unused="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        let outcome = wait_for_old_instance_to_end(other.id(), std::time::Duration::from_secs(20));
        let elapsed = started.elapsed();
        drop(other.stdin.take());
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(outcome, OldInstanceWait::NotOurs);
        assert!(elapsed < std::time::Duration::from_secs(5));
    }

    #[cfg(windows)]
    #[test]
    fn the_old_instance_of_the_same_program_is_waited_on_until_it_ends() {
        // This test binary stands in for the old instance: same image, exits soon.
        let mut old = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no_such_test_for_the_restart_hand_off"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let outcome = wait_for_old_instance_to_end(old.id(), std::time::Duration::from_secs(60));
        let _ = old.wait();
        assert_eq!(outcome, OldInstanceWait::Ended);
    }
}
