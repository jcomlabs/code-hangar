//! Write one local file in place through a single verified handle.
//!
//! A temp file plus rename replaces the file record: it drops hard links (the
//! other names keep the old text), every alternate data stream (including the
//! download mark, `Zone.Identifier`), explicit permissions, the owner, the
//! creation time and the file id. Writing through the existing record keeps all
//! of them, and needs only write access to the file itself.
//!
//! The handle denies other writers and deleters for as long as it is open, and it
//! is bound to the identity inspected before the open: the same volume and file
//! index, not a link, not a folder, not an online-only file. The ancestors are
//! proved again after the open, so a junction swapped in during the open is
//! caught before a byte is read or written.
//!
//! An in-place write is not crash-atomic. Callers keep a verified copy of the
//! previous bytes and record the save as pending before the first byte is
//! written, so a torn write is always detectable and recoverable.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) enum InPlaceOpenError {
    /// The file carries the read-only attribute.
    ReadOnly,
    /// Another app holds the file open without letting others write to it.
    InUse,
    /// Windows refused write access for another reason.
    NoPermission,
    /// A link, junction, folder, online-only file, or an identity that changed
    /// while opening. The detail is for logs and tests; people see
    /// [`InPlaceOpenError::not_saved_message`].
    NotPlainLocalFile(#[allow(dead_code)] String),
    Io(io::Error),
}

impl InPlaceOpenError {
    /// The refusal in the words the Viewer and the project editor show. Every
    /// variant is returned before anything was written.
    pub(crate) fn not_saved_message(&self) -> String {
        match self {
            Self::ReadOnly => "Not saved: this file is marked read-only. To change it, clear Read-only in the file's Properties, then save again. Nothing was changed.".to_string(),
            Self::InUse => "Not saved: another app has this file open and isn't letting others change it. Close it there, then save again. Nothing was changed.".to_string(),
            Self::NoPermission => "Not saved: Windows doesn't let you change this file. Nothing was changed.".to_string(),
            Self::NotPlainLocalFile(_) => "Not saved: this is a link, a folder or an online-only file, so Code Hangar won't change it. Nothing was changed.".to_string(),
            Self::Io(error) => format!("Not saved: Code Hangar couldn't open the file ({error}). Nothing was changed."),
        }
    }
}

impl std::fmt::Display for InPlaceOpenError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.not_saved_message())
    }
}

/// One open, identity-bound, write-capable handle. The identity fields are
/// read by the project save path for hard-linked files (edit_snapshot).
#[allow(dead_code)]
pub(crate) struct InPlaceFile {
    /// Decimal volume serial, the same spelling as `FileIdentity.volume_id`.
    pub(crate) volume_id: String,
    /// Decimal 64-bit file index, the same spelling as `FileIdentity.inode_key`.
    pub(crate) file_id: String,
    /// How many names (hard links) the file has.
    pub(crate) link_count: u32,
    file: File,
}

impl InPlaceFile {
    /// Read the whole file from offset 0. Refuses (InvalidData) above `max_bytes`.
    pub(crate) fn read_all(&mut self, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the file is larger than Code Hangar can edit here",
            ));
        }
        Ok(bytes)
    }

    /// The open handle itself, for what a copy of the file carries over.
    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    /// Replace the whole contents in place: write from offset 0, cut the file
    /// to the new length, and flush it to disk.
    pub(crate) fn replace_contents(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(bytes)?;
        self.file.set_len(bytes.len() as u64)?;
        self.file.sync_all()
    }

    /// Test-only crash boundary used by app-removal recovery tests. It writes
    /// through this real identity-bound handle, leaves a durable malformed
    /// prefix, and deliberately does not attempt rollback. Production calls it
    /// only behind a test hook that is permanently false outside `cfg(test)`.
    pub(crate) fn replace_with_torn_prefix_for_test(&mut self, bytes: &[u8]) -> io::Result<()> {
        let prefix = bytes.len().min(7);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&bytes[..prefix])?;
        self.file.set_len(prefix as u64)?;
        self.file.sync_all()
    }

    /// Every name of this file, as drive paths: the name it was opened by
    /// (in its real, long spelling) and each hard link. An in-place write
    /// changes the text under all of them.
    pub(crate) fn names(&self) -> io::Result<Vec<PathBuf>> {
        file_names(&self.file)
    }
}

/// Every name (hard link) of the open file `file`, as drive paths such as
/// `C:\dir\file.md`, spelled the way Windows stores them (long names, no
/// trailing dots). At most 1024 names, the NTFS limit.
#[cfg(windows)]
pub(crate) fn file_names(file: &File) -> io::Result<Vec<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_HANDLE_EOF, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileNameW, FindNextFileNameW, VOLUME_NAME_DOS, VOLUME_NAME_NONE,
    };

    let drive_form = final_path(file, VOLUME_NAME_DOS)?;
    let volume_relative = final_path(file, VOLUME_NAME_NONE)?;
    if volume_relative.is_empty() || !drive_form.ends_with(&volume_relative) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file's drive path and volume path don't agree",
        ));
    }
    let root = drive_form[..drive_form.len() - volume_relative.len()].to_vec();
    let mut query = drive_form.clone();
    query.push(0);

    struct FindGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for FindGuard {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful FindFirstFileNameW and
            // is closed exactly once, here.
            unsafe {
                FindClose(self.0);
            }
        }
    }

    let to_path = |name: &[u16]| {
        let end = name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len());
        let mut full = root.clone();
        full.extend_from_slice(&name[..end]);
        strip_verbatim_drive_prefix(PathBuf::from(std::ffi::OsString::from_wide(&full)))
    };
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: `query` is NUL-terminated and outlives the call; `buffer` holds
    // `length` writable UTF-16 units.
    let find = unsafe { FindFirstFileNameW(query.as_ptr(), 0, &mut length, buffer.as_mut_ptr()) };
    if find == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let find = FindGuard(find);
    let mut names = vec![to_path(&buffer)];
    loop {
        buffer.iter_mut().for_each(|unit| *unit = 0);
        let mut length = buffer.len() as u32;
        // SAFETY: `find.0` is an open name-search handle; `buffer` holds
        // `length` writable UTF-16 units.
        if unsafe { FindNextFileNameW(find.0, &mut length, buffer.as_mut_ptr()) } == 0 {
            // SAFETY: reads the calling thread's last error only.
            if unsafe { GetLastError() } == ERROR_HANDLE_EOF {
                break;
            }
            return Err(io::Error::last_os_error());
        }
        names.push(to_path(&buffer));
        if names.len() > 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the file reports more names than NTFS allows",
            ));
        }
    }
    Ok(names)
}

#[cfg(windows)]
fn final_path(file: &File, flags: u32) -> io::Result<Vec<u16>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let mut buffer = vec![0u16; 32_768];
    // SAFETY: the handle is open for the life of `file`; `buffer` holds
    // `buffer.len()` writable UTF-16 units.
    let written = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            flags,
        )
    };
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    if written as usize >= buffer.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the path is longer than Code Hangar reads",
        ));
    }
    buffer.truncate(written as usize);
    Ok(buffer)
}

#[cfg(windows)]
fn strip_verbatim_drive_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 2
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':' =>
        {
            PathBuf::from(rest)
        }
        _ => path,
    }
}

/// Other systems: a file with one name is known by that name only; the other
/// names of a hard-linked file can't be listed, so callers refuse it.
#[cfg(not(windows))]
pub(crate) fn file_names(file: &File) -> io::Result<Vec<PathBuf>> {
    use std::os::unix::fs::MetadataExt;
    let _ = file.metadata()?.nlink();
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the names of this file can't be listed here",
    ))
}

#[cfg(windows)]
pub(crate) fn open_in_place(path: &Path) -> Result<InPlaceFile, InPlaceOpenError> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, OPEN_EXISTING,
    };

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;

    let (expected_volume, expected_index) = inspect_before_open(path)?;

    unsafe extern "system" {
        fn CreateFileW(
            lpfilename: *const u16,
            dwdesiredaccess: u32,
            dwsharemode: u32,
            lpsecurityattributes: *const std::ffi::c_void,
            dwcreationdisposition: u32,
            dwflagsandattributes: u32,
            htemplatefile: HANDLE,
        ) -> HANDLE;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call; no
    // security attributes or template handle are passed.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            // Readers may keep reading; nobody else may write, rename or delete
            // the file while this handle is open.
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION) => InPlaceOpenError::InUse,
            Some(ERROR_ACCESS_DENIED) => {
                if std::fs::symlink_metadata(path)
                    .map(|metadata| metadata.permissions().readonly())
                    .unwrap_or(false)
                {
                    InPlaceOpenError::ReadOnly
                } else {
                    InPlaceOpenError::NoPermission
                }
            }
            _ => InPlaceOpenError::Io(error),
        });
    }
    // SAFETY: `handle` is a unique owned handle returned by CreateFileW. From
    // here the `File` closes it on every return path.
    let file = unsafe { File::from_raw_handle(handle as _) };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` is open and `info` is a valid, writable output struct.
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(InPlaceOpenError::Io(io::Error::last_os_error()));
    }
    let attributes = info.dwFileAttributes;
    if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the path is a folder".to_string(),
        ));
    }
    if attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
    {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the file is a link or an online-only file".to_string(),
        ));
    }
    if attributes & FILE_ATTRIBUTE_READONLY != 0 {
        return Err(InPlaceOpenError::ReadOnly);
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if info.dwVolumeSerialNumber != expected_volume || index != expected_index {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the file changed while Code Hangar was opening it".to_string(),
        ));
    }
    // The same double proof as the preview opener: a parent swapped for a
    // junction during the open is caught before any byte moves.
    hangar_fs::validate_local_content_ancestors(path)
        .map_err(|error| InPlaceOpenError::NotPlainLocalFile(error.to_string()))?;
    Ok(InPlaceFile {
        volume_id: info.dwVolumeSerialNumber.to_string(),
        file_id: index.to_string(),
        link_count: info.nNumberOfLinks,
        file,
    })
}

#[cfg(windows)]
fn inspect_before_open(path: &Path) -> Result<(u32, u64), InPlaceOpenError> {
    let identity = hangar_fs::validate_local_content_path(path)
        .map_err(|error| InPlaceOpenError::NotPlainLocalFile(error.to_string()))?;
    let metadata = std::fs::symlink_metadata(path).map_err(InPlaceOpenError::Io)?;
    if !metadata.is_file() {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the path is not a regular file".to_string(),
        ));
    }
    if identity.readonly {
        return Err(InPlaceOpenError::ReadOnly);
    }
    let volume = identity
        .volume_id
        .as_deref()
        .and_then(|value| value.parse::<u32>().ok());
    let index = identity
        .inode_key
        .as_deref()
        .and_then(|value| value.parse::<u64>().ok());
    volume.zip(index).ok_or_else(|| {
        InPlaceOpenError::NotPlainLocalFile(
            "the file's identity could not be checked before opening".to_string(),
        )
    })
}

#[cfg(not(windows))]
pub(crate) fn open_in_place(path: &Path) -> Result<InPlaceFile, InPlaceOpenError> {
    use std::os::unix::fs::MetadataExt;

    let identity = hangar_fs::validate_local_content_path(path)
        .map_err(|error| InPlaceOpenError::NotPlainLocalFile(error.to_string()))?;
    let metadata = std::fs::symlink_metadata(path).map_err(InPlaceOpenError::Io)?;
    if !metadata.is_file() {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the path is not a regular file".to_string(),
        ));
    }
    if identity.readonly {
        return Err(InPlaceOpenError::ReadOnly);
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => InPlaceOpenError::NoPermission,
            _ => InPlaceOpenError::Io(error),
        })?;
    let opened = file.metadata().map_err(InPlaceOpenError::Io)?;
    if opened.dev() != metadata.dev() || opened.ino() != metadata.ino() {
        return Err(InPlaceOpenError::NotPlainLocalFile(
            "the file changed while Code Hangar was opening it".to_string(),
        ));
    }
    Ok(InPlaceFile {
        volume_id: opened.dev().to_string(),
        file_id: opened.ino().to_string(),
        link_count: opened.nlink() as u32,
        file,
    })
}

// ---------------------------------------------------------------------------
// Old copies: notas.md, notas.old.md, notas.old.old.md, …
// ---------------------------------------------------------------------------

// Before the Viewer writes a file it keeps the text from before as
// `<stem>.old<ext>`. An existing `.old` copy first becomes `.old.old`, and so
// on: the more "old" in the name, the older the text. There is no limit other
// than the longest name Windows allows.

// Where the chain lives: by default in Code
// Hangar's own `old-copies` folder, mirrored by the original file's full path
// (`<data>\old-copies\C\Users\user\Notas\notas.old.md`), never inside the
// person's folders, where an AI tool could read a copy as if it were current.
// A Settings switch keeps it next to the file instead, except in folders AI
// tools load by themselves ([`AI_AUTOLOADED_FOLDERS`]), where a copy would
// become a live command or rule. Copies an earlier build made next to files
// stay there and are still listed.

// Every step holds a handle of the chain's folder that keeps it (and every
// folder above it) from being renamed, deleted or swapped for a link, renames
// each entry through a handle of that entry relative to the held folder, never
// replaces anything, and flushes the folder before the file itself is written.
// The chain has at most one gap while it moves, and moving it again closes
// that gap, so a rotation cut short by a crash is finished by the next save
// with nothing overwritten.

/// Code Hangar's folder of old copies, next to its data file.
pub(crate) const OLD_COPIES_FOLDER: &str = "old-copies";

/// Folders that AI tools load by themselves, with the tool that loads them. A
/// file anywhere inside one (letter case aside) always keeps its old copies in
/// Code Hangar's folder: `deploy.old.md` next to `.claude/commands/deploy.md`
/// would show up as a `/deploy.old` command, and `x.old.mdc` in `.cursor/rules`
/// would be applied as a rule.
pub(crate) const AI_AUTOLOADED_FOLDERS: &[(&str, &str)] = &[
    (".claude/commands", "Claude Code"),
    (".claude/agents", "Claude Code"),
    (".claude/skills", "Claude Code"),
    (".claude/hooks", "Claude Code"),
    (".claude/rules", "Claude Code"),
    (".claude/output-styles", "Claude Code"),
    (".cursor/rules", "Cursor"),
    (".cursor/commands", "Cursor"),
    (".github/prompts", "GitHub Copilot"),
    (".github/instructions", "GitHub Copilot"),
    (".github/chatmodes", "GitHub Copilot"),
    (".github/agents", "GitHub Copilot"),
    (".windsurf/rules", "Windsurf"),
    (".windsurf/workflows", "Windsurf"),
    (".devin/rules", "Windsurf"),
    (".clinerules", "Cline"),
    (".roo/rules", "Roo Code"),
    (".roo/commands", "Roo Code"),
    (".continue/rules", "Continue"),
    (".continue/prompts", "Continue"),
    (".kiro/steering", "Kiro"),
    (".amazonq/rules", "Amazon Q"),
    (".codex/prompts", "Codex"),
    (".gemini/commands", "Gemini CLI"),
    (".qwen/commands", "Qwen Code"),
    (".opencode/command", "opencode"),
    (".opencode/agent", "opencode"),
    (".augment/rules", "Augment"),
    (".agent/rules", "Antigravity"),
    (".agent/workflows", "Antigravity"),
    (".kilocode/rules", "Kilo Code"),
    (".kilocode/workflows", "Kilo Code"),
    // Cline's global rules and workflows (Documents\Cline\Rules, …\Workflows).
    ("cline/rules", "Cline"),
    ("cline/workflows", "Cline"),
];

/// The folder AI tools load by themselves that `target` is in (as written in
/// [`AI_AUTOLOADED_FOLDERS`]), and the tool that loads it. Besides the folder
/// exactly as listed, `.claude/…/commands` counts (a plugin's commands deep
/// inside `.claude`), and so does `claude/commands` without the dot (a
/// dotfiles folder a junction in the profile points to). The folder is read
/// as written. Callers validate and pin the file's complete local ancestry
/// before this classification is used; this helper deliberately stays lexical
/// so an AI-folder decision can never resolve a mutable ancestor or a UNC path.
pub(crate) fn ai_autoloaded_folder(target: &Path) -> Option<(&'static str, &'static str)> {
    let folder = target.parent()?;
    autoloaded_in(folder)
}

fn autoloaded_in(folder: &Path) -> Option<(&'static str, &'static str)> {
    let parts: Vec<String> = folder
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    AI_AUTOLOADED_FOLDERS.iter().copied().find(|(folder, _)| {
        let wanted: Vec<&str> = folder.split('/').collect();
        if parts
            .windows(wanted.len())
            .any(|window| window.iter().zip(&wanted).all(|(have, want)| have == want))
        {
            return true;
        }
        let [root, leaf] = wanted.as_slice() else {
            return false;
        };
        let bare = root.trim_start_matches('.');
        parts.iter().enumerate().any(|(index, part)| {
            let below = &parts[index + 1..];
            // `.claude\plugins\…\commands`: anywhere below the dot folder.
            (root.starts_with('.') && part == root && below.iter().any(|have| have == leaf))
                // `claude\commands`: the same folder without its dot.
                || (part == bare && below.first().is_some_and(|have| have == leaf))
        })
    })
}

/// Where one chain of old copies lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyPlace {
    /// Code Hangar's `old-copies` folder, mirrored by the file's drive and
    /// its path on that drive (`vol-<ID>\…`, see `viewer_volume`).
    AppFolder,
    /// Code Hangar's `old-copies` folder as an earlier Code Hangar mirrored
    /// it, by the drive letter (`E\…`). Still listed and put back; nothing
    /// new goes there. Two drives that used the same letter share it, so
    /// the Viewer says a copy there may be from the other drive.
    AppFolderByLetter,
    /// Next to the file, in the person's own folder.
    NextToFile,
}

impl CopyPlace {
    /// The name the journal and the interface use.
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::AppFolder => "appFolder",
            Self::AppFolderByLetter => "appFolderEarlier",
            Self::NextToFile => "nextToFile",
        }
    }

    /// Read back a [`CopyPlace::tag`]. A journal written before the choice
    /// existed has none: its copy was kept next to the file.
    pub(crate) fn from_tag(tag: Option<&str>) -> Option<Self> {
        match tag {
            None | Some("nextToFile") => Some(Self::NextToFile),
            Some("appFolder") => Some(Self::AppFolder),
            Some("appFolderEarlier") => Some(Self::AppFolderByLetter),
            Some(_) => None,
        }
    }

    /// Where a journal's copy is. A journal kept under an older key (one
    /// with the drive letter, `by_drive` false) was written when Code
    /// Hangar's folder was mirrored by the letter, so its `appFolder` is the
    /// earlier mirror.
    pub(crate) fn of_journal(tag: Option<&str>, by_drive: bool) -> Option<Self> {
        match Self::from_tag(tag)? {
            Self::AppFolder if !by_drive => Some(Self::AppFolderByLetter),
            place => Some(place),
        }
    }

    /// True for Code Hangar's own folder, in either layout.
    pub(crate) fn in_app_folder(self) -> bool {
        matches!(self, Self::AppFolder | Self::AppFolderByLetter)
    }

    /// Where a new old copy of `target` goes: Code Hangar's folder, unless the
    /// person asked for copies next to their files and `target` isn't in a
    /// folder AI tools load by themselves.
    pub(crate) fn for_new_copy(target: &Path, keep_next_to_file: bool) -> Self {
        if keep_next_to_file && ai_autoloaded_folder(target).is_none() {
            Self::NextToFile
        } else {
            Self::AppFolder
        }
    }
}

/// `path` in the extended-length form (`\\?\C:\…`, `\\?\UNC\server\…`), so
/// Code Hangar's own mirrored folders work past 260 characters. Only a clean
/// absolute drive or network path is changed: a path already in that form, a
/// relative one, or one with `.`, `..` or `/` is returned as it is (that form
/// takes those literally).
#[cfg(windows)]
pub(crate) fn extended(path: &Path) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    if text.contains('/')
        || text.starts_with(r"\\?\")
        || text.starts_with(r"\\.\")
        || text.split('\\').any(|part| part == "." || part == "..")
    {
        return path.to_path_buf();
    }
    let bytes = text.as_bytes();
    if let Some(rest) = text.strip_prefix(r"\\") {
        let mut out = std::ffi::OsString::from(r"\\?\UNC\");
        out.push(rest);
        return PathBuf::from(out);
    }
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let mut out = std::ffi::OsString::from(r"\\?\");
        out.push(path.as_os_str());
        return PathBuf::from(out);
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
pub(crate) fn extended(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// True when a folder on the way to `target` tells `Notas.md` from `notas.md`
/// (a case-sensitive folder), so two files there must never share a draft, a
/// journal or a chain of old copies. A network folder that can't say (a WSL
/// or Linux share) counts as one that does.
#[cfg(windows)]
pub(crate) fn exact_case_path(target: &Path) -> bool {
    let network = target.to_string_lossy().starts_with(r"\\");
    let Some(folder) = target.parent() else {
        return false;
    };
    for ancestor in folder.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match folder_is_case_sensitive(ancestor) {
            Some(true) => return true,
            Some(false) => {}
            None if network => return true,
            None => {}
        }
    }
    false
}

/// Other systems tell letter case apart everywhere.
#[cfg(not(windows))]
pub(crate) fn exact_case_path(_target: &Path) -> bool {
    true
}

/// True only when a folder on the way to `target` SAID it tells `Notas.md`
/// from `notas.md`. Unlike [`exact_case_path`], a network folder that can't
/// say counts as one that doesn't: this is the answer for judging two
/// spellings to be two files, where "maybe one file" is the careful side.
/// Whenever this is true, [`exact_case_path`] is true too.
#[cfg(windows)]
pub(crate) fn case_sensitivity_known(target: &Path) -> bool {
    let Some(folder) = target.parent() else {
        return false;
    };
    folder
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .any(|ancestor| folder_is_case_sensitive(ancestor) == Some(true))
}

/// Other systems tell letter case apart everywhere.
#[cfg(not(windows))]
pub(crate) fn case_sensitivity_known(_target: &Path) -> bool {
    true
}

/// One spelling of `target` for the keys and the `exact-<hash>` branch of a
/// file under a folder that tells letter case apart, whichever way the path
/// was typed (`c:\dev\lx\Notas.md`, `C:/dev/lx/Notas.md`, `C:\DEV\lx\…`): the
/// spelling Windows stores, read from a handle of the file (or of its folder,
/// when the file doesn't exist yet), without the `\\?\` prefix. When neither
/// can be opened: `/` as `\` and the drive letter in capitals.
#[cfg(windows)]
pub(crate) fn exact_case_spelling(target: &Path) -> String {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::VOLUME_NAME_DOS;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let stored = |path: &Path| -> Option<PathBuf> {
        let handle = std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(extended(path))
            .ok()?;
        let wide = final_path(&handle, VOLUME_NAME_DOS).ok()?;
        Some(strip_verbatim_drive_prefix(PathBuf::from(
            std::ffi::OsString::from_wide(&wide),
        )))
    };
    let spelled = stored(target).or_else(|| {
        let name = target.file_name()?;
        Some(stored(target.parent()?)?.join(name))
    });
    let text = spelled
        .unwrap_or_else(|| target.to_path_buf())
        .to_string_lossy()
        .replace('/', "\\");
    let text = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        format!("{}{}", (bytes[0] as char).to_ascii_uppercase(), &text[1..])
    } else {
        text
    }
}

#[cfg(not(windows))]
pub(crate) fn exact_case_spelling(target: &Path) -> String {
    target.to_string_lossy().to_string()
}

#[cfg(windows)]
fn folder_is_case_sensitive(folder: &Path) -> Option<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandleEx;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    // FILE_INFO_BY_HANDLE_CLASS::FileCaseSensitiveInfo and its one flag.
    const FILE_CASE_SENSITIVE_INFO: i32 = 23;
    const FILE_CS_FLAG_CASE_SENSITIVE_DIR: u32 = 0x0000_0001;
    let handle = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(extended(folder))
        .ok()?;
    let mut flags: u32 = 0;
    // SAFETY: the handle is open for the life of `handle`; `flags` is a
    // writable 4-byte FILE_CASE_SENSITIVE_INFO.
    let read = unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle() as _,
            FILE_CASE_SENSITIVE_INFO,
            (&mut flags as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    (read != 0).then_some(flags & FILE_CS_FLAG_CASE_SENSITIVE_DIR != 0)
}

fn no_folder() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "the file has no folder")
}

/// The folder that holds `target`'s chain of old copies in `place`. In Code
/// Hangar's folder the chain is mirrored by the file's drive and its path on
/// that drive (`vol-<ID>\Users\user\Notas`, see `viewer_volume`), so two
/// different files, even on two drives that Windows gave the same letter,
/// never share a chain. A file under a folder that tells letter case apart
/// gets its own `exact-<hash>` branch first, because the mirror itself can't
/// tell `Notas` from `notas`. A network path keeps the mirror it always had
/// (`UNC\server\share\…`); a drive Code Hangar can't tell is refused.
/// [`CopyPlace::AppFolderByLetter`] is the earlier mirror, by drive letter.
pub(crate) fn chain_folder(
    target: &Path,
    place: CopyPlace,
    data_dir: &Path,
) -> io::Result<PathBuf> {
    let folder = target.parent().ok_or_else(no_folder)?;
    match place {
        CopyPlace::NextToFile => Ok(folder.to_path_buf()),
        CopyPlace::AppFolderByLetter => letter_mirror(target, data_dir),
        CopyPlace::AppFolder if crate::viewer_volume::is_network_path(target) => {
            letter_mirror(target, data_dir)
        }
        CopyPlace::AppFolder => drive_mirror(target, data_dir),
    }
}

/// `<data>\old-copies\[exact-<hash>\]vol-<ID>\<folders on the drive>`.
fn drive_mirror(target: &Path, data_dir: &Path) -> io::Result<PathBuf> {
    let unknown = || {
        io::Error::new(
            io::ErrorKind::Unsupported,
            crate::viewer_volume::DRIVE_UNKNOWN,
        )
    };
    let exact = exact_case_path(target);
    let spelled = if exact {
        PathBuf::from(exact_case_spelling(target))
    } else {
        target.to_path_buf()
    };
    let (id, below) = crate::viewer_volume::drive_and_path(&spelled).ok_or_else(unknown)?;
    let mut mirror = data_dir.join(OLD_COPIES_FOLDER);
    if exact {
        // One branch whichever way the path was typed, and one per drive.
        let key = format!("{id}|{}", below.to_string_lossy());
        let hash = blake3::hash(key.as_bytes()).to_hex();
        mirror.push(format!("exact-{}", &hash.as_str()[..16]));
    }
    mirror.push(format!("vol-{id}"));
    if let Some(folders) = below.parent() {
        for component in folders.components() {
            match component {
                std::path::Component::Normal(part) => mirror.push(part),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "the file's location can't be mirrored",
                    ))
                }
            }
        }
    }
    Ok(mirror)
}

/// The mirror an earlier Code Hangar used, by the file's full path: the drive
/// letter (`C`) or `UNC\server\share`, then every folder.
fn letter_mirror(target: &Path, data_dir: &Path) -> io::Result<PathBuf> {
    let folder = target.parent().ok_or_else(no_folder)?;
    let mut mirror = data_dir.join(OLD_COPIES_FOLDER);
    let mut spelled_folder = None;
    if exact_case_path(target) {
        // One branch and one mirror whichever way the path was typed.
        let plain = exact_case_spelling(target);
        let hash = blake3::hash(plain.as_bytes()).to_hex();
        mirror.push(format!("exact-{}", &hash.as_str()[..16]));
        spelled_folder = Path::new(&plain).parent().map(Path::to_path_buf);
    }
    let folder = spelled_folder.as_deref().unwrap_or(folder);
    for component in folder.components() {
        match component {
            std::path::Component::Prefix(prefix) => match prefix.kind() {
                std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => {
                    mirror.push((letter as char).to_ascii_uppercase().to_string());
                }
                std::path::Prefix::UNC(server, share)
                | std::path::Prefix::VerbatimUNC(server, share) => {
                    mirror.push("UNC");
                    mirror.push(server);
                    mirror.push(share);
                }
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "the file's location can't be mirrored",
                    ))
                }
            },
            std::path::Component::RootDir => {}
            std::path::Component::Normal(part) => mirror.push(part),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the file's location can't be mirrored",
                ))
            }
        }
    }
    Ok(mirror)
}

/// The longest name one folder entry may have on NTFS, in UTF-16 units.
const MAX_NAME_UNITS: usize = 255;

/// Marks the temporary file the copy is written to before it gets its name.
const TEMP_COPY_MARK: &str = ".codehangar-copy-";

/// The largest temporary copy Code Hangar reads back to settle it.
const MAX_TEMP_COPY_BYTES: usize = 4 * 1024 * 1024;

/// The largest download mark carried onto an old copy.
const MAX_DOWNLOAD_MARK_BYTES: u64 = 64 * 1024;

/// `name` split before its extension: `notas.md` → (`notas`, `.md`). A name
/// with no extension, or a dot name like `.gitignore`, has none.
fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) if index > 0 => (&name[..index], &name[index..]),
        _ => (name, ""),
    }
}

/// `name` with `depth` `.old` parts before its extension: (`notas.md`, 2) →
/// `notas.old.old.md`.
pub(crate) fn old_copy_name(name: &str, depth: usize) -> String {
    let (stem, extension) = split_name(name);
    format!("{stem}{}{extension}", ".old".repeat(depth))
}

/// The file this name is an old copy of (`notas.old.md` → `notas.md`), if the
/// name is shaped like one.
pub(crate) fn old_copy_base(name: &str) -> Option<String> {
    let (stem, extension) = split_name(name);
    match stem.strip_suffix(".old") {
        Some(base) if !base.is_empty() => Some(format!("{base}{extension}")),
        // A name with no extension keeps its copies at the end: `Makefile.old`.
        _ if extension == ".old" && !stem.is_empty() => Some(stem.to_string()),
        _ => None,
    }
}

/// How deep `candidate` is in `name`'s chain (`notas.old.old.md` → 2), or None
/// when it isn't one of its old copies. Letter case counts only when `exact`
/// (a folder that tells `Notas.md` from `notas.md`).
fn old_copy_depth(name: &str, candidate: &str, exact: bool) -> Option<usize> {
    let (stem, extension) = split_name(name);
    let fold = |text: &str| {
        if exact {
            text.to_string()
        } else {
            text.to_lowercase()
        }
    };
    let candidate = fold(candidate);
    let stem = fold(stem);
    let extension = fold(extension);
    let middle = candidate.strip_prefix(&stem)?.strip_suffix(&extension)?;
    if middle.is_empty() || !middle.len().is_multiple_of(4) {
        return None;
    }
    let depth = middle.len() / 4;
    (middle == ".old".repeat(depth)).then_some(depth)
}

fn fits_in_a_name(name: &str) -> bool {
    name.encode_utf16().count() <= MAX_NAME_UNITS
}

/// True when Windows can name an old copy of a file called `name`: a name of
/// 252 characters or more leaves no room for `.old`.
pub(crate) fn name_leaves_room_for_old_copy(name: &str) -> bool {
    fits_in_a_name(&old_copy_name(name, 1))
}

/// Why an old copy can't be kept, in the words the Viewer shows. Every
/// variant is returned before the file itself changed.
#[derive(Debug)]
pub(crate) enum OldCopyError {
    /// The file's own name leaves no room for `.old`.
    NameTooLong,
    /// The next name in the chain would be longer than Windows allows.
    ChainTooLong(String),
    /// An entry in the chain is a link, a folder or an online-only file, and
    /// nothing in the chain moved.
    NotPlain(String),
    /// The same, found after some copies already moved one deeper.
    StoppedPartway(String),
    /// The folder that holds the chain is a link or an online-only folder.
    FolderNotPlain,
    /// In Code Hangar's own folder, an old copy's name is taken by a mirrored
    /// folder, or a mirrored folder's name by an old copy (a file `config`
    /// next to a folder `config.old`). Both are Code Hangar's own entries, so
    /// the person is never asked to move one.
    MirrorClash(String),
    /// The copy couldn't get the file's permissions or download mark.
    Marks(io::Error),
    Io(String, io::Error),
}

impl OldCopyError {
    pub(crate) fn not_saved_message(&self) -> String {
        match self {
            Self::NameTooLong => "Not saved: this file's name is too long to keep an old copy of it. Windows allows 255 characters in a name, and an old copy adds \".old\". Give the file a shorter name, then save again. Nothing was changed.".to_string(),
            Self::ChainTooLong(oldest) => format!("Not saved: this file has so many old copies that Windows can't name another one. Move or delete the oldest ({oldest}), then save again. Nothing was changed."),
            Self::NotPlain(name) => format!("Not saved: {name} is a link, a folder or an online-only file, so Code Hangar won't move it to keep the old copy. Move it away, then save again. Nothing was changed."),
            Self::StoppedPartway(name) => format!("Not saved: {name} is a link, a folder or an online-only file, so Code Hangar stopped moving the old copies to make room. Some old copies now have one more \"old\" in their name. None was lost, and the file itself wasn't changed."),
            Self::FolderNotPlain => "Not saved: the folder that holds this file's old copies is a link or an online-only folder, so Code Hangar won't use it. Nothing was changed.".to_string(),
            Self::MirrorClash(name) => format!("Not saved: Code Hangar can't keep an old copy of this file in its old copies folder, because the name {name} is already used there for another file's copies. Turn on \"Keep the old copy next to the file\" in Settings, or rename the file, then save again. Nothing was changed."),
            Self::Marks(error) => format!("Not saved: Code Hangar couldn't give the old copy the same permissions and download mark as the file ({error}). Nothing was changed."),
            Self::Io(name, error) if name.is_empty() => format!("Not saved: Code Hangar couldn't keep the old copy ({error}). The file itself wasn't changed."),
            Self::Io(name, error) => format!("Not saved: Code Hangar couldn't keep the old copy ({name}: {error}). The file itself wasn't changed."),
        }
    }
}

/// One old copy found in a chain.
#[derive(Debug, Clone)]
pub(crate) struct OldCopyEntry {
    pub(crate) depth: usize,
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) bytes: u64,
    pub(crate) modified: Option<std::time::SystemTime>,
}

#[cfg(windows)]
fn link_or_online(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    metadata.file_type().is_symlink()
        || metadata.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
}

#[cfg(not(windows))]
fn link_or_online(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn plain_file_metadata(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file() && !link_or_online(metadata)
}

fn plain_folder_metadata(metadata: &std::fs::Metadata) -> bool {
    metadata.is_dir() && !link_or_online(metadata)
}

/// The file name of `target`.
fn name_of(target: &Path) -> io::Result<String> {
    target
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the file name isn't text"))
}

/// The old copies of the file called `name` in `folder`, newest first. Only
/// plain files are listed; a folder that isn't there has none.
pub(crate) fn list_chain(folder: &Path, name: &str, exact: bool) -> io::Result<Vec<OldCopyEntry>> {
    let reader = match std::fs::read_dir(extended(folder)) {
        Ok(reader) => reader,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut copies = Vec::new();
    for entry in reader {
        let Ok(entry) = entry else { continue };
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        let Some(depth) = old_copy_depth(name, &entry_name, exact) else {
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !plain_file_metadata(&metadata) {
            continue;
        }
        copies.push(OldCopyEntry {
            depth,
            path: folder.join(&entry_name),
            name: entry_name,
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
        });
    }
    copies.sort_by_key(|copy| copy.depth);
    Ok(copies)
}

/// Read one entry of a chain, at most `max + 1` bytes, through a handle that
/// doesn't follow a link or download an online-only file. The bool says
/// whether the whole file fit.
pub(crate) fn read_chain_entry(path: &Path, max: usize) -> io::Result<(Vec<u8>, bool)> {
    let file = open_entry(path, false)?;
    let mut bytes = Vec::new();
    (&file).take(max as u64 + 1).read_to_end(&mut bytes)?;
    let complete = bytes.len() <= max;
    if !complete {
        bytes.truncate(max);
    }
    Ok((bytes, complete))
}

/// Open the plain file at `path` without following a link or recalling an
/// online-only file, to read it or (`rename`) to give it a new name. Anything
/// else is refused (InvalidData).
fn open_entry(path: &Path, rename: bool) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const GENERIC_READ: u32 = 0x8000_0000;
        const DELETE: u32 = 0x0001_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const FILE_SHARE_ALL: u32 = 0x0000_0007;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        if rename {
            options
                .access_mode(DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
                .share_mode(FILE_SHARE_ALL);
        } else {
            options
                .access_mode(GENERIC_READ)
                .share_mode(FILE_SHARE_READ);
        }
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    }
    #[cfg(not(windows))]
    {
        let _ = rename;
        options.read(true);
        // The name checked is the one opened: no link is followed.
        if !plain_file_metadata(&std::fs::symlink_metadata(path)?) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a plain local file",
            ));
        }
    }
    let file = options.open(extended(path))?;
    if !plain_file_metadata(&file.metadata()?) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a plain local file",
        ));
    }
    Ok(file)
}

/// A chain's leaf folder, held open for as long as the chain moves. The handle
/// prevents replacement of that exact leaf and anchors relative renames. It is
/// deliberately paired with the complete ancestor pins stored by
/// [`OldCopyPlan`]; a leaf handle alone cannot bind an absolute Windows path.
pub(crate) struct PinnedFolder {
    path: PathBuf,
    handle: File,
}

/// Pin every existing directory from the local volume root through the folder
/// that contains `target`. Keep the returned handles alive around every later
/// absolute-path operation: a handle for the leaf alone does not stop a mutable
/// ancestor from being renamed and replaced.
pub(crate) fn pin_target_ancestor_chain(target: &Path) -> io::Result<Vec<File>> {
    let parent = target.parent().ok_or_else(no_folder)?;
    hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(parent)
}

impl PinnedFolder {
    fn open(path: &Path) -> io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
            const FILE_ADD_FILE: u32 = 0x0000_0002;
            const FILE_TRAVERSE: u32 = 0x0000_0020;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            // Readers and writers of its entries are let in; nobody may
            // rename or delete the folder itself.
            const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            options
                .access_mode(
                    FILE_LIST_DIRECTORY
                        | FILE_ADD_FILE
                        | FILE_TRAVERSE
                        | FILE_READ_ATTRIBUTES
                        | SYNCHRONIZE,
                )
                .share_mode(FILE_SHARE_READ_WRITE)
                .custom_flags(
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT
                        | FILE_FLAG_OPEN_NO_RECALL,
                );
        }
        #[cfg(not(windows))]
        {
            options.read(true);
            if !plain_folder_metadata(&std::fs::symlink_metadata(path)?) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a plain local folder",
                ));
            }
        }
        let handle = options.open(extended(path))?;
        if !plain_folder_metadata(&handle.metadata()?) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a plain local folder",
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            handle,
        })
    }

    /// An entry of this folder, spelled for a file-system call.
    fn entry(&self, name: &str) -> PathBuf {
        extended(&self.path).join(name)
    }

    /// Ask Windows to write the folder's new names to disk now, so they are
    /// there before the file itself changes. Best effort: some drives can't.
    fn flush(&self) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: the handle is open for the life of `self`.
            unsafe {
                windows_sys::Win32::Storage::FileSystem::FlushFileBuffers(
                    self.handle.as_raw_handle() as _,
                );
            }
        }
        #[cfg(not(windows))]
        {
            let _ = self.handle.sync_all();
        }
    }
}

/// The file an old copy is kept of, for the permissions and download mark it
/// carries onto the copy.
pub(crate) struct CopySource<'a> {
    pub(crate) path: &'a Path,
    pub(crate) file: &'a File,
}

/// Where the text from before a save goes, and which old copies move first.
pub(crate) struct OldCopyPlan {
    /// Full source ancestry, acquired before case/volume inspection and kept
    /// until the chain rotation has finished.
    _target_ancestor_pins: Vec<File>,
    /// Full destination ancestry, acquired after safe component-by-component
    /// creation and kept around every absolute path reconstructed below.
    _chain_ancestor_pins: Vec<File>,
    /// App-owned component guards make each mirror directory private and keep
    /// it from being replaced. Empty for a next-to-file chain.
    _private_chain: Vec<crate::PinnedLocalDirectory>,
    folder: PinnedFolder,
    name: String,
    place: CopyPlace,
    /// The lowest depth with nothing there: copies 1..free move one deeper.
    free: usize,
}

impl std::fmt::Debug for OldCopyPlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OldCopyPlan")
            .field("folder", &self.folder.path)
            .field("name", &self.name)
            .field("place", &self.place)
            .field("free", &self.free)
            .finish()
    }
}

impl OldCopyPlan {
    /// Look at `target`'s chain in `place`, holding its folder, without
    /// changing anything (Code Hangar's own folder is created if needed).
    pub(crate) fn prepare(
        target: &Path,
        place: CopyPlace,
        data_dir: &Path,
    ) -> Result<Self, OldCopyError> {
        // This must precede `chain_folder`: drive/case inspection in the mirror
        // calculation uses path-based Windows APIs.
        let target_ancestor_pins = pin_target_ancestor_chain(target)
            .map_err(|error| OldCopyError::Io(String::new(), error))?;
        let name = name_of(target).map_err(|error| OldCopyError::Io(String::new(), error))?;
        if !name_leaves_room_for_old_copy(&name) {
            return Err(OldCopyError::NameTooLong);
        }
        let folder = chain_folder(target, place, data_dir)
            .map_err(|error| OldCopyError::Io(String::new(), error))?;
        let (mut chain_ancestor_pins, private_chain) = if place.in_app_folder() {
            prepare_private_mirror_chain(data_dir, &folder)?
        } else {
            (Vec::new(), Vec::new())
        };
        chain_ancestor_pins.extend(
            hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(&folder)
                .map_err(|error| OldCopyError::Io(String::new(), error))?,
        );
        let pinned = PinnedFolder::open(&folder).map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => OldCopyError::FolderNotPlain,
            _ => OldCopyError::Io(String::new(), error),
        })?;
        // With the folder held, prove again that nothing on the way to it is
        // a link: from here on nothing on the way can change.
        let proved = match place {
            CopyPlace::NextToFile => hangar_fs::validate_local_content_ancestors(target),
            CopyPlace::AppFolder | CopyPlace::AppFolderByLetter => {
                app_folder_is_plain(data_dir, &folder)
            }
        };
        if proved.is_err() {
            return Err(OldCopyError::FolderNotPlain);
        }
        let mut depth = 1;
        loop {
            let candidate = old_copy_name(&name, depth);
            if !fits_in_a_name(&candidate) {
                return Err(OldCopyError::ChainTooLong(old_copy_name(&name, depth - 1)));
            }
            match std::fs::symlink_metadata(pinned.entry(&candidate)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(OldCopyError::Io(candidate, error)),
                Ok(metadata) if plain_file_metadata(&metadata) => depth += 1,
                // A folder Code Hangar mirrored for another file's copies.
                Ok(metadata) if place.in_app_folder() && plain_folder_metadata(&metadata) => {
                    return Err(OldCopyError::MirrorClash(candidate))
                }
                Ok(_) => return Err(OldCopyError::NotPlain(candidate)),
            }
        }
        Ok(Self {
            _target_ancestor_pins: target_ancestor_pins,
            _chain_ancestor_pins: chain_ancestor_pins,
            _private_chain: private_chain,
            folder: pinned,
            name,
            place,
            free: depth,
        })
    }

    pub(crate) fn place(&self) -> CopyPlace {
        self.place
    }

    /// The name the text from before gets: `notas.old.md`.
    pub(crate) fn newest_name(&self) -> String {
        old_copy_name(&self.name, 1)
    }

    pub(crate) fn newest_path(&self) -> PathBuf {
        self.folder.path.join(self.newest_name())
    }

    /// The folder that holds the chain, as Code Hangar shows it.
    #[cfg(test)]
    pub(crate) fn folder(&self) -> &Path {
        &self.folder.path
    }

    /// Every name this plan creates or moves, for the same checks as the file.
    pub(crate) fn names(&self) -> Vec<PathBuf> {
        (1..=self.free)
            .map(|depth| self.folder.path.join(old_copy_name(&self.name, depth)))
            .collect()
    }

    /// A new, unused name for the temporary copy in the chain's folder.
    pub(crate) fn temp_name(&self) -> String {
        new_temp_name()
    }
}

/// Create Code Hangar's mirror one directory at a time beneath a fully pinned
/// app-data ancestry. `create_dir_all` cannot be used here: a component swapped
/// between its checks could redirect a later component to another local tree or
/// a network reparse target.
fn prepare_private_mirror_chain(
    data_dir: &Path,
    folder: &Path,
) -> Result<(Vec<File>, Vec<crate::PinnedLocalDirectory>), OldCopyError> {
    let data_parent = data_dir.parent().ok_or_else(|| {
        OldCopyError::Io(
            String::new(),
            io::Error::new(io::ErrorKind::InvalidInput, "the data folder has no parent"),
        )
    })?;
    let data_parent_pins =
        hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(data_parent)
            .map_err(|error| OldCopyError::Io(String::new(), error))?;

    let mut guards = Vec::new();
    let data_guard = crate::prepare_private_storage_root(data_dir)
        .map_err(|error| OldCopyError::Io(String::new(), io::Error::other(error)))?;
    data_guard
        .verify()
        .map_err(|error| OldCopyError::Io(String::new(), io::Error::other(error)))?;
    guards.push(data_guard);

    let root = data_dir.join(OLD_COPIES_FOLDER);
    let below = folder.strip_prefix(&root).map_err(|_| {
        OldCopyError::Io(
            String::new(),
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the folder isn't in Code Hangar's old copies folder",
            ),
        )
    })?;
    let root_guard = crate::prepare_private_storage_directory(&root)
        .map_err(|error| OldCopyError::Io(String::new(), io::Error::other(error)))?;
    root_guard
        .verify()
        .map_err(|error| OldCopyError::Io(String::new(), io::Error::other(error)))?;
    guards.push(root_guard);

    let mut current = root;
    for part in below.components() {
        let std::path::Component::Normal(name) = part else {
            return Err(OldCopyError::Io(
                String::new(),
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the old-copy mirror has a non-local component",
                ),
            ));
        };
        current.push(name);
        match crate::prepare_private_storage_root(&current) {
            Ok(guard) => {
                guard
                    .verify()
                    .map_err(|error| OldCopyError::Io(String::new(), io::Error::other(error)))?;
                guards.push(guard);
            }
            Err(error) => {
                let occupied_by_file = std::fs::symlink_metadata(extended(&current))
                    .is_ok_and(|metadata| metadata.is_file());
                if occupied_by_file {
                    return Err(OldCopyError::MirrorClash(
                        name.to_string_lossy().into_owned(),
                    ));
                }
                return Err(OldCopyError::Io(String::new(), io::Error::other(error)));
            }
        }
    }
    Ok((data_parent_pins, guards))
}

/// A new, unused name for a temporary copy.
fn new_temp_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    // Short whatever the file's name, so it always fits in a name.
    format!("{TEMP_COPY_MARK}{}-{nanos}.tmp", std::process::id())
}

impl OldCopyPlan {
    /// Write `bytes` to `temp_name` in the chain's folder (a new file, flushed
    /// and read back), give it the permissions (next to the file only) and the
    /// download mark of `source`, move every old copy one deeper, then give the
    /// copy the newest name and flush the folder. Nothing is ever replaced.
    pub(crate) fn keep(
        &self,
        temp_name: &str,
        bytes: &[u8],
        source: Option<CopySource<'_>>,
    ) -> Result<(), OldCopyError> {
        let temp_path = self.folder.entry(temp_name);
        let permissions = source
            .as_ref()
            .filter(|_| self.place == CopyPlace::NextToFile)
            .map(|source| source.file);
        let temp = write_new_copy(&temp_path, bytes, permissions, self.place.in_app_folder())
            .map_err(|error| OldCopyError::Io(temp_name.to_string(), error))?;
        let result = (|| {
            if let Some(source) = source {
                carry_marks(&source, &temp, &temp_path, false).map_err(OldCopyError::Marks)?;
            }
            self.make_room()?;
            let newest = self.newest_name();
            rename_open_no_replace_in(&temp, &temp_path, &self.folder, &newest)
                .map_err(|error| OldCopyError::Io(newest, error))
        })();
        drop(temp);
        if result.is_err() {
            remove_temp_in(&self.folder, temp_name);
        } else {
            self.folder.flush();
        }
        result
    }

    /// Give a verified temporary copy left by a save cut short the newest
    /// name, after moving the chain one deeper.
    fn adopt(&self, temp_name: &str) -> Result<(), OldCopyError> {
        let temp_path = self.folder.entry(temp_name);
        let temp = open_entry(&temp_path, true).map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => OldCopyError::NotPlain(temp_name.to_string()),
            _ => OldCopyError::Io(temp_name.to_string(), error),
        })?;
        self.make_room()?;
        let newest = self.newest_name();
        rename_open_no_replace_in(&temp, &temp_path, &self.folder, &newest)
            .map_err(|error| OldCopyError::Io(newest, error))?;
        self.folder.flush();
        Ok(())
    }

    /// Move every old copy in front of the first gap one deeper, oldest first.
    fn make_room(&self) -> Result<(), OldCopyError> {
        let mut moved = false;
        for depth in (1..self.free).rev() {
            let from = old_copy_name(&self.name, depth);
            let to = old_copy_name(&self.name, depth + 1);
            rename_entry_no_replace(&self.folder, &from, &to).map_err(|error| {
                match (error.kind(), moved) {
                    (io::ErrorKind::InvalidData, false) => OldCopyError::NotPlain(from.clone()),
                    (io::ErrorKind::InvalidData, true) => {
                        OldCopyError::StoppedPartway(from.clone())
                    }
                    _ => OldCopyError::Io(from.clone(), error),
                }
            })?;
            moved = true;
        }
        Ok(())
    }
}

/// Every folder from Code Hangar's `old-copies` folder down to `folder` is a
/// plain local folder.
fn app_folder_is_plain(data_dir: &Path, folder: &Path) -> io::Result<()> {
    let root = data_dir.join(OLD_COPIES_FOLDER);
    let below = folder.strip_prefix(&root).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the folder isn't in Code Hangar's old copies folder",
        )
    })?;
    let mut current = root;
    let check = |path: &Path| -> io::Result<()> {
        if plain_folder_metadata(&std::fs::symlink_metadata(extended(path))?) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a plain local folder",
            ))
        }
    };
    check(&current)?;
    for part in below.components() {
        current.push(part);
        check(&current)?;
    }
    Ok(())
}

fn is_temp_copy_name(temp: &str) -> bool {
    temp.contains(TEMP_COPY_MARK) && !temp.contains(['\\', '/', ':'])
}

/// Settle a temporary copy a save left in `target`'s chain folder (a crash
/// before it got its name). It is never deleted unchecked: when it holds
/// exactly the text from before that save (`before_hash`) and the file no
/// longer does, it is the only copy of that text, so it joins the chain as the
/// newest old copy. Otherwise (a copy cut short, or the file still holds that
/// text) it is removed.
pub(crate) fn settle_temp_copy(
    target: &Path,
    place: CopyPlace,
    data_dir: &Path,
    temp: &str,
    before_hash: &str,
    file_holds_before: bool,
) -> Result<(), OldCopyError> {
    if !is_temp_copy_name(temp) {
        return Ok(());
    }
    let _target_ancestor_pins = pin_target_ancestor_chain(target)
        .map_err(|error| OldCopyError::Io(String::new(), error))?;
    let folder = chain_folder(target, place, data_dir)
        .map_err(|error| OldCopyError::Io(String::new(), error))?;
    // A missing or untrusted crash-copy chain is deliberately left alone. If
    // it exists, hold every ancestor before the first metadata/content read.
    let _chain_ancestor_pins =
        match hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(&folder) {
            Ok(pins) => pins,
            Err(_) => return Ok(()),
        };
    let bytes = match read_chain_entry(&folder.join(temp), MAX_TEMP_COPY_BYTES) {
        Ok((bytes, true)) => bytes,
        Ok((_, false)) => {
            remove_temp_copy(&folder, temp);
            return Ok(());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        // Anything else (a link, a folder) is left as it is.
        Err(_) => return Ok(()),
    };
    if !file_holds_before && blake3::hash(&bytes).to_hex().as_str() == before_hash {
        // When the newest old copy already holds that text, the copy got its
        // name and this one is a spare.
        let name = name_of(target).map_err(|error| OldCopyError::Io(String::new(), error))?;
        let newest = read_chain_entry(&folder.join(old_copy_name(&name, 1)), MAX_TEMP_COPY_BYTES);
        if !matches!(newest, Ok((ref copy, true)) if *copy == bytes) {
            return OldCopyPlan::prepare(target, place, data_dir)?.adopt(temp);
        }
    }
    remove_temp_copy(&folder, temp);
    Ok(())
}

/// Keep a temporary copy a save left in `target`'s chain folder as the newest
/// old copy, whatever it holds, and never remove it. For a journal an earlier
/// Code Hangar kept under the drive letter: it may be about another drive that
/// used the same letter, so the copy is never judged against this file. A
/// missing copy, or anything but a plain file, is left as it is.
pub(crate) fn keep_temp_copy(
    target: &Path,
    place: CopyPlace,
    data_dir: &Path,
    temp: &str,
) -> Result<(), OldCopyError> {
    if !is_temp_copy_name(temp) {
        return Ok(());
    }
    let _target_ancestor_pins = pin_target_ancestor_chain(target)
        .map_err(|error| OldCopyError::Io(String::new(), error))?;
    let folder = chain_folder(target, place, data_dir)
        .map_err(|error| OldCopyError::Io(String::new(), error))?;
    let _chain_ancestor_pins =
        match hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(&folder) {
            Ok(pins) => pins,
            Err(_) => return Ok(()),
        };
    match std::fs::symlink_metadata(extended(&folder.join(temp))) {
        Ok(metadata) if plain_file_metadata(&metadata) => {}
        _ => return Ok(()),
    }
    OldCopyPlan::prepare(target, place, data_dir)?.adopt(temp)
}

/// Remove a temporary copy left in `folder`. Only a plain file with the temp
/// mark is removed.
pub(crate) fn remove_temp_copy(folder: &Path, temp: &str) {
    if !is_temp_copy_name(temp) {
        return;
    }
    let path = extended(folder).join(temp);
    if std::fs::symlink_metadata(&path).is_ok_and(|metadata| plain_file_metadata(&metadata)) {
        let _ = std::fs::remove_file(path);
    }
}

fn remove_temp_in(folder: &PinnedFolder, temp: &str) {
    remove_temp_copy(&folder.path, temp);
}

/// Create `path` as a new file (never an existing name), write `bytes`, flush
/// them to disk and read them back. The returned handle may rename the file
/// and set its permissions.
fn write_new_copy(
    path: &Path,
    bytes: &[u8],
    permissions_from: Option<&File>,
    private: bool,
) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const DELETE: u32 = 0x0001_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        options
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE | WRITE_DAC)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    }
    let mut file = options.open(path)?;
    let secured: io::Result<()> = (|| {
        #[cfg(windows)]
        {
            if let Some(source) = permissions_from {
                copy_permissions(source, &file)?;
            } else if private {
                hangar_fs::apply_current_user_private_dacl(&file, false)?;
            }
        }
        #[cfg(not(windows))]
        let _ = (permissions_from, private);
        Ok(())
    })();
    if let Err(error) = secured {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    let written = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        file.seek(SeekFrom::Start(0))?;
        let mut back = Vec::with_capacity(bytes.len());
        (&mut file)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut back)?;
        if back != bytes {
            return Err(io::Error::other("the copy didn't read back the same"));
        }
        Ok(())
    })();
    if let Err(error) = written {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

/// Give the temporary copy what a copy of the file loses: its permissions
/// (`permissions`, for a copy next to the file) and its download mark, the
/// `Zone.Identifier` stream Windows uses to warn before opening a downloaded
/// file. A drive without permissions or streams has nothing to carry.
fn carry_marks(
    source: &CopySource<'_>,
    temp: &File,
    temp_path: &Path,
    permissions: bool,
) -> io::Result<()> {
    #[cfg(windows)]
    {
        if permissions {
            copy_permissions(source.file, temp)?;
        }
        copy_download_mark(source.path, temp_path)?;
    }
    #[cfg(not(windows))]
    {
        let _ = (source, temp, temp_path, permissions);
    }
    Ok(())
}

/// The file's permission list (DACL) as Windows stores it, or None when it
/// has none to copy (a drive without permissions, or a list that lets
/// everyone in).
#[cfg(all(windows, test))]
pub(crate) fn permission_list(file: &File) -> io::Result<Option<Vec<u64>>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::{
        GetKernelObjectSecurity, GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION,
    };
    let handle = file.as_raw_handle() as _;
    let mut needed = 0u32;
    // SAFETY: a size query: no buffer is written.
    unsafe {
        GetKernelObjectSecurity(
            handle,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Ok(None);
    }
    // u64 cells keep the descriptor aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `buffer` holds at least `needed` writable bytes.
    if unsafe {
        GetKernelObjectSecurity(
            handle,
            DACL_SECURITY_INFORMATION,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut present = 0;
    let mut dacl = std::ptr::null_mut();
    let mut defaulted = 0;
    // SAFETY: `buffer` holds the self-relative descriptor just read.
    if unsafe {
        GetSecurityDescriptorDacl(
            buffer.as_mut_ptr().cast(),
            &mut present,
            &mut dacl,
            &mut defaulted,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // No list, or a NULL list (everyone may do anything): never copied, so
    // the copy keeps what its folder gives it.
    if present == 0 || dacl.is_null() {
        return Ok(None);
    }
    Ok(Some(buffer))
}

#[cfg(windows)]
pub(crate) fn copy_permissions(from: &File, to: &File) -> io::Result<()> {
    hangar_fs::copy_windows_dacl(from, to)
}

#[cfg(windows)]
fn download_mark_path(path: &Path) -> PathBuf {
    let mut stream = extended(path).into_os_string();
    stream.push(":Zone.Identifier");
    PathBuf::from(stream)
}

#[cfg(windows)]
fn copy_download_mark(from: &Path, to: &Path) -> io::Result<()> {
    const ERROR_INVALID_NAME: i32 = 123;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    let mark = match std::fs::File::open(download_mark_path(from)) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_DOWNLOAD_MARK_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_DOWNLOAD_MARK_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the download mark is larger than Code Hangar copies",
                ));
            }
            bytes
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        // A drive without streams (FAT, exFAT) has no mark to carry.
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(ERROR_INVALID_NAME | ERROR_INVALID_PARAMETER)
            ) =>
        {
            return Ok(())
        }
        Err(error) => return Err(error),
    };
    let mut stream = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(download_mark_path(to))?;
    stream.write_all(&mark)?;
    stream.sync_all()
}

/// Rename the plain file `from` in the held folder to `to` in the same folder,
/// through a handle of that very entry: a link, a folder or an online-only
/// file is refused (InvalidData), and an existing `to` is never replaced
/// (AlreadyExists).
fn rename_entry_no_replace(folder: &PinnedFolder, from: &str, to: &str) -> io::Result<()> {
    let path = folder.entry(from);
    let file = open_entry(&path, true)?;
    rename_open_no_replace_in(&file, &path, folder, to)
}

/// Give the open `file` the name `to` in the held `folder`: the new name is
/// relative to that folder's handle, never a path looked up again.
#[cfg(windows)]
fn rename_open_no_replace_in(
    file: &File,
    _from: &Path,
    folder: &PinnedFolder,
    to: &str,
) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;
    const ERROR_FILE_EXISTS: i32 = 80;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    // FILE_INFORMATION_CLASS::FileRenameInformation. kernel32's
    // SetFileInformationByHandle refuses a name relative to RootDirectory, so
    // the rename goes to the same system call it wraps.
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

    if to.is_empty() || to.contains(['\\', '/', ':']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a new name must be a plain name in the same folder",
        ));
    }
    let name: Vec<u16> = to.encode_utf16().collect();
    let header = std::mem::size_of::<FILE_RENAME_INFO>();
    let name_bytes = name.len() * 2;
    let total = header + name_bytes;
    // u64 cells keep the structure aligned; the name runs past the header's
    // one-unit array, which the size passed below covers.
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buffer` holds at least `total` zeroed, 8-aligned bytes: the
    // header plus the name and a terminating NUL unit (the header's own unit).
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = folder.handle.as_raw_handle() as _;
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
    // SAFETY: both handles are open for the life of their `File`s; `info`
    // points to `total` initialized bytes laid out as FILE_RENAME_INFORMATION
    // (the same layout as FILE_RENAME_INFO); `status_block` is writable.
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
        // SAFETY: converts a status code; no memory is touched.
        let code = unsafe { RtlNtStatusToDosError(status) };
        let error = io::Error::from_raw_os_error(code as i32);
        return Err(match error.raw_os_error() {
            Some(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS) => io::Error::new(
                io::ErrorKind::AlreadyExists,
                "something already has that name",
            ),
            _ => error,
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_open_no_replace_in(
    file: &File,
    from: &Path,
    folder: &PinnedFolder,
    to: &str,
) -> io::Result<()> {
    let _ = file;
    if to.is_empty() || to.contains(['\\', '/']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a new name must be a plain name in the same folder",
        ));
    }
    // The link-then-unlink pair never replaces `to`.
    std::fs::hard_link(from, folder.entry(to))?;
    std::fs::remove_file(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next_to(target: &Path) -> Result<OldCopyPlan, OldCopyError> {
        OldCopyPlan::prepare(target, CopyPlace::NextToFile, Path::new("unused"))
    }

    fn listed(folder: &Path, name: &str) -> Vec<(usize, String)> {
        list_chain(folder, name, false)
            .unwrap()
            .into_iter()
            .map(|copy| (copy.depth, copy.name))
            .collect()
    }

    #[test]
    fn old_copies_are_named_before_the_extension() {
        assert_eq!(old_copy_name("notas.md", 1), "notas.old.md");
        assert_eq!(old_copy_name("notas.md", 3), "notas.old.old.old.md");
        assert_eq!(old_copy_name("archive.tar.gz", 1), "archive.tar.old.gz");
        assert_eq!(old_copy_name("Makefile", 2), "Makefile.old.old");
        assert_eq!(old_copy_name(".gitignore", 1), ".gitignore.old");
        assert_eq!(old_copy_base("notas.old.md").as_deref(), Some("notas.md"));
        assert_eq!(old_copy_base("Makefile.old").as_deref(), Some("Makefile"));
        assert_eq!(old_copy_base("notas.md"), None);
        assert_eq!(old_copy_base(".old"), None);
        assert_eq!(
            old_copy_depth("notas.md", "Notas.OLD.old.md", false),
            Some(2)
        );
        assert_eq!(old_copy_depth("notas.md", "notas.md", false), None);
        assert_eq!(old_copy_depth("notas.md", "notas.older.md", false), None);
        assert_eq!(old_copy_depth("notas.md", "notas.old.new.md", false), None);
        let temp = new_temp_name();
        assert!(temp.starts_with(".codehangar-copy-"), "{temp}");
        assert!(temp.ends_with(".tmp") && !temp.contains(['\\', '/', ':']));
    }

    /// V9: in a folder that tells letter case apart, `Notas.md` and
    /// `notas.md` are two files and never share a chain.
    #[test]
    fn letter_case_counts_only_in_a_folder_that_tells_it_apart() {
        assert_eq!(old_copy_depth("notas.md", "Notas.old.md", true), None);
        assert_eq!(old_copy_depth("Notas.md", "Notas.old.md", true), Some(1));
        assert_eq!(old_copy_depth("notas.md", "notas.OLD.md", true), None);
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("Notas.old.md"), "upper\n").unwrap();
        assert_eq!(listed(temp.path(), "notas.md").len(), 1);
        assert!(list_chain(temp.path(), "notas.md", true)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn the_folders_ai_tools_load_by_themselves_are_one_list() {
        for (path, folder, tool) in [
            (
                r"C:\p\.claude\commands\deploy.md",
                ".claude/commands",
                "Claude Code",
            ),
            (
                r"C:\p\.claude\commands\ops\deploy.md",
                ".claude/commands",
                "Claude Code",
            ),
            (
                r"C:\p\.CLAUDE\Agents\review.md",
                ".claude/agents",
                "Claude Code",
            ),
            (
                r"C:\p\.claude\skills\pdf\SKILL.md",
                ".claude/skills",
                "Claude Code",
            ),
            (r"C:\p\.cursor\rules\x.mdc", ".cursor/rules", "Cursor"),
            (
                r"C:\p\.github\prompts\a.prompt.md",
                ".github/prompts",
                "GitHub Copilot",
            ),
            (r"C:\p\.windsurf\rules\r.md", ".windsurf/rules", "Windsurf"),
            (r"C:\p\.clinerules\style.md", ".clinerules", "Cline"),
            (r"C:\p\.agent\rules\r.md", ".agent/rules", "Antigravity"),
            (
                r"C:\p\.agent\workflows\ship.md",
                ".agent/workflows",
                "Antigravity",
            ),
            (r"C:\p\.kilocode\rules\r.md", ".kilocode/rules", "Kilo Code"),
            (
                r"C:\Users\user\Documents\Cline\Rules\r.md",
                "cline/rules",
                "Cline",
            ),
            // A plugin's commands and agents, deep inside `.claude`.
            (
                r"C:\Users\user\.claude\plugins\marketplaces\m\plugins\p\commands\x.md",
                ".claude/commands",
                "Claude Code",
            ),
            (
                r"C:\Users\user\.claude\plugins\cache\p\agents\a.md",
                ".claude/agents",
                "Claude Code",
            ),
            // A dotfiles folder a junction in the profile points to.
            (
                r"D:\dotfiles\claude\commands\deploy.md",
                ".claude/commands",
                "Claude Code",
            ),
        ] {
            assert_eq!(
                ai_autoloaded_folder(Path::new(path)),
                Some((folder, tool)),
                "{path}"
            );
            // Even with the switch on, these keep their copies in Code Hangar's folder.
            assert_eq!(
                CopyPlace::for_new_copy(Path::new(path), true),
                CopyPlace::AppFolder,
                "{path}"
            );
        }
        for path in [
            r"C:\p\notes\deploy.md",
            r"C:\p\.claude\settings.json",
            r"C:\p\commands\.claude\x.md",
            r"C:\p\.cursorrules",
            r"C:\p\CLAUDE.md",
            // Without the dot, only the folder right below counts.
            r"D:\dotfiles\claude\notes\commands\x.md",
            // GitHub Actions, not a folder Copilot loads.
            r"C:\p\.github\workflows\ci.md",
        ] {
            assert_eq!(ai_autoloaded_folder(Path::new(path)), None, "{path}");
            assert_eq!(
                CopyPlace::for_new_copy(Path::new(path), true),
                CopyPlace::NextToFile
            );
            assert_eq!(
                CopyPlace::for_new_copy(Path::new(path), false),
                CopyPlace::AppFolder
            );
        }
        // Every entry is lower case and `/`-separated, at most two folders deep.
        for (folder, tool) in AI_AUTOLOADED_FOLDERS {
            assert!(
                *folder == folder.to_lowercase() && folder.split('/').count() <= 2,
                "{folder}"
            );
            assert!(!folder.contains('\\') && !tool.is_empty(), "{folder}");
        }
        assert_eq!(CopyPlace::from_tag(None), Some(CopyPlace::NextToFile));
        assert_eq!(
            CopyPlace::from_tag(Some("appFolder")),
            Some(CopyPlace::AppFolder)
        );
        assert_eq!(CopyPlace::from_tag(Some("elsewhere")), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_earlier_app_folder_mirrors_the_full_path_and_never_mixes_two_files() {
        let data = Path::new(r"C:\Data");
        let mirror = |path: &str| {
            chain_folder(Path::new(path), CopyPlace::AppFolderByLetter, data)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        // A path that doesn't exist can't be case-sensitive: the plain mirror.
        assert_eq!(
            mirror(r"C:\Users\user\Notas-codehangar-test\notas.md"),
            r"C:\Data\old-copies\C\Users\user\Notas-codehangar-test"
        );
        assert_eq!(
            mirror(r"d:\x\y.md"),
            r"C:\Data\old-copies\D\x",
            "the drive letter is one folder"
        );
        assert_ne!(mirror(r"C:\a\b\n.md"), mirror(r"C:\a\c\n.md"));
        // A network path is mirrored under UNC and marked exact (it can't say).
        let unc = mirror(r"\\server\share\docs\n.md");
        assert!(unc.starts_with(r"C:\Data\old-copies\exact-"), "{unc}");
        assert!(unc.ends_with(r"\UNC\server\share\docs"), "{unc}");
        assert_eq!(
            chain_folder(Path::new(r"C:\a\n.md"), CopyPlace::NextToFile, data).unwrap(),
            PathBuf::from(r"C:\a")
        );
        assert_eq!(extended(Path::new(r"C:\a\b")), PathBuf::from(r"\\?\C:\a\b"));
        assert_eq!(
            extended(Path::new(r"\\server\share\x")),
            PathBuf::from(r"\\?\UNC\server\share\x")
        );
        assert_eq!(
            extended(Path::new(r"C:\a\..\b")),
            PathBuf::from(r"C:\a\..\b")
        );
    }

    /// F9: Code Hangar's folder is mirrored by the drive, not its letter. Two
    /// drives Windows gave the same letter never share a chain; the same
    /// drive under another letter keeps its chain; a drive Code Hangar can't
    /// tell gets none (fail closed); a network path keeps its old mirror.
    #[cfg(windows)]
    #[test]
    fn the_app_folder_mirrors_the_drive_so_two_drives_on_one_letter_never_share_a_chain() {
        use crate::viewer_volume::{use_provider, Drive, DriveOf};
        let data = Path::new(r"C:\Data");
        let on = |id: &'static str, root: &'static str| {
            move |_: &Path| {
                DriveOf::Known(Drive {
                    id: id.to_string(),
                    root: PathBuf::from(root),
                })
            }
        };
        let mirror = |path: &str| chain_folder(Path::new(path), CopyPlace::AppFolder, data);
        let first = {
            let _drive = use_provider(on("AAAA1111", r"E:\"));
            mirror(r"E:\notes-codehangar-test\plan.md").unwrap()
        };
        assert_eq!(
            first,
            PathBuf::from(r"C:\Data\old-copies\vol-AAAA1111\notes-codehangar-test")
        );
        let second = {
            let _drive = use_provider(on("BBBB2222", r"E:\"));
            mirror(r"E:\notes-codehangar-test\plan.md").unwrap()
        };
        assert_ne!(first, second, "two drives on E: share a chain");
        let moved = {
            let _drive = use_provider(on("AAAA1111", r"F:\"));
            mirror(r"F:\notes-codehangar-test\plan.md").unwrap()
        };
        assert_eq!(first, moved, "the same drive under F: lost its chain");
        {
            let _drive = use_provider(|_| DriveOf::Unknown);
            assert!(mirror(r"E:\notes-codehangar-test\plan.md").is_err());
            // The earlier mirror is still worked out, to list what is there.
            assert_eq!(
                chain_folder(
                    Path::new(r"E:\notes-codehangar-test\plan.md"),
                    CopyPlace::AppFolderByLetter,
                    data
                )
                .unwrap(),
                PathBuf::from(r"C:\Data\old-copies\E\notes-codehangar-test")
            );
        }
        // A journal under a drive letter names the earlier mirror.
        assert_eq!(
            CopyPlace::of_journal(Some("appFolder"), false),
            Some(CopyPlace::AppFolderByLetter)
        );
        assert_eq!(
            CopyPlace::of_journal(Some("appFolder"), true),
            Some(CopyPlace::AppFolder)
        );
        assert_eq!(
            CopyPlace::from_tag(Some(CopyPlace::AppFolderByLetter.tag())),
            Some(CopyPlace::AppFolderByLetter)
        );
    }

    #[test]
    fn each_save_moves_the_old_copies_one_deeper_and_never_replaces_one() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("notas.md");
        std::fs::write(&target, "v3\n").unwrap();
        for (index, text) in ["v0\n", "v1\n", "v2\n"].iter().enumerate() {
            let plan = next_to(&target).unwrap();
            assert_eq!(plan.free, index + 1);
            let name = plan.temp_name();
            plan.keep(&name, text.as_bytes(), None).unwrap();
            assert!(
                !temp.path().join(&name).exists(),
                "the temp copy got its name"
            );
        }
        let read = |name: &str| std::fs::read_to_string(temp.path().join(name)).unwrap();
        assert_eq!(read("notas.old.md"), "v2\n");
        assert_eq!(read("notas.old.old.md"), "v1\n");
        assert_eq!(read("notas.old.old.old.md"), "v0\n");
        assert_eq!(read("notas.md"), "v3\n");
        assert_eq!(
            listed(temp.path(), "notas.md"),
            vec![
                (1, "notas.old.md".to_string()),
                (2, "notas.old.old.md".to_string()),
                (3, "notas.old.old.old.md".to_string())
            ]
        );
    }

    #[test]
    fn in_the_app_folder_the_chain_is_created_mirrored_and_named_the_same() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("person");
        std::fs::create_dir_all(&folder).unwrap();
        let data = temp.path().join("data");
        let target = folder.join("notas.md");
        std::fs::write(&target, "now\n").unwrap();
        for text in ["v0\n", "v1\n"] {
            let plan = OldCopyPlan::prepare(&target, CopyPlace::AppFolder, &data).unwrap();
            assert!(plan.folder().starts_with(data.join(OLD_COPIES_FOLDER)));
            let name = plan.temp_name();
            plan.keep(&name, text.as_bytes(), None).unwrap();
        }
        let chain = chain_folder(&target, CopyPlace::AppFolder, &data).unwrap();
        assert_eq!(
            listed(&chain, "notas.md"),
            vec![
                (1, "notas.old.md".to_string()),
                (2, "notas.old.old.md".to_string())
            ]
        );
        // Nothing was written in the person's folder.
        let beside: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(beside.len(), 1, "{beside:?}");
        let (bytes, complete) = read_chain_entry(&chain.join("notas.old.md"), 64).unwrap();
        assert!(complete);
        assert_eq!(bytes, b"v1\n");
    }

    #[cfg(windows)]
    #[test]
    fn old_copy_plan_pins_source_and_destination_ancestors_against_tree_swaps() {
        let temp = tempfile::tempdir().unwrap();
        let source_ancestor = temp.path().join("source-ancestor");
        let source_folder = source_ancestor.join("leaf");
        std::fs::create_dir_all(&source_folder).unwrap();
        let target = source_folder.join("note.md");
        std::fs::write(&target, "before\n").unwrap();

        let storage_ancestor = temp.path().join("storage-ancestor");
        std::fs::create_dir(&storage_ancestor).unwrap();
        let data = storage_ancestor.join("data");
        let plan = OldCopyPlan::prepare(&target, CopyPlace::AppFolder, &data).unwrap();

        // These are the two swap windows that used to exist after validation:
        // a mutable source ancestor before mirror calculation, and an app-data
        // ancestor before an absolute old-copy path was opened.
        assert!(std::fs::rename(&source_ancestor, temp.path().join("source-moved")).is_err());
        assert!(std::fs::rename(&storage_ancestor, temp.path().join("storage-moved")).is_err());

        let temp_name = plan.temp_name();
        plan.keep(&temp_name, b"before\n", None).unwrap();
        assert_eq!(
            std::fs::read_to_string(plan.newest_path()).unwrap(),
            "before\n"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "before\n");
    }

    #[test]
    fn old_copy_plan_refuses_unc_before_mirror_or_metadata_work() {
        let error = OldCopyPlan::prepare(
            Path::new(r"\\codehangar-invalid-host\share\note.md"),
            CopyPlace::AppFolder,
            Path::new(r"C:\CodeHangarData"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            OldCopyError::Io(_, ref source)
                if source.kind() == io::ErrorKind::InvalidInput
                    || source.kind() == io::ErrorKind::PermissionDenied
        ));
    }

    #[test]
    fn a_mirrored_folder_and_an_old_copy_with_one_name_never_ask_to_move_code_hangars_folder() {
        for folder_first in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let person = temp.path().join("person");
            // A file `config` next to a folder `config.old`.
            std::fs::create_dir_all(person.join("config.old")).unwrap();
            let data = temp.path().join("data");
            let config = person.join("config");
            let inner = person.join("config.old").join("y.txt");
            std::fs::write(&config, "c\n").unwrap();
            std::fs::write(&inner, "y\n").unwrap();
            let save = |target: &Path| {
                let plan = OldCopyPlan::prepare(target, CopyPlace::AppFolder, &data)?;
                let name = plan.temp_name();
                plan.keep(&name, b"before\n", None)
            };
            let (first, second) = if folder_first {
                (&inner, &config)
            } else {
                (&config, &inner)
            };
            save(first).unwrap();
            let error = save(second).unwrap_err();
            assert!(
                matches!(error, OldCopyError::MirrorClash(ref name) if name == "config.old"),
                "{error:?}"
            );
            let message = error.not_saved_message();
            assert!(!message.contains("Move it away"), "{message}");
            assert!(message.contains("Nothing was changed"), "{message}");
        }
    }

    #[test]
    fn a_rotation_cut_short_is_finished_by_the_next_save() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("notas.md");
        std::fs::write(&target, "now\n").unwrap();
        // A crash moved notas.old.old.md one deeper, then stopped: a gap at 2.
        std::fs::write(temp.path().join("notas.old.md"), "newer\n").unwrap();
        std::fs::write(temp.path().join("notas.old.old.old.md"), "older\n").unwrap();
        let plan = next_to(&target).unwrap();
        assert_eq!(plan.free, 2);
        let name = plan.temp_name();
        plan.keep(&name, b"newest\n", None).unwrap();
        let read = |name: &str| std::fs::read_to_string(temp.path().join(name)).unwrap();
        assert_eq!(read("notas.old.md"), "newest\n");
        assert_eq!(read("notas.old.old.md"), "newer\n");
        assert_eq!(read("notas.old.old.old.md"), "older\n");
    }

    #[test]
    fn a_folder_in_the_chain_is_never_moved() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("notas.md");
        std::fs::write(&target, "now\n").unwrap();
        std::fs::create_dir(temp.path().join("notas.old.md")).unwrap();
        let error = next_to(&target).unwrap_err();
        assert!(matches!(error, OldCopyError::NotPlain(ref name) if name == "notas.old.md"));
        assert!(error.not_saved_message().contains("notas.old.md"));
        assert!(error.not_saved_message().ends_with("Nothing was changed."));
        assert!(temp.path().join("notas.old.md").is_dir());
        // Found after some copies already moved, the message says so instead.
        let partway = OldCopyError::StoppedPartway("notas.old.md".to_string());
        assert!(!partway.not_saved_message().contains("Nothing was changed"));
        assert!(partway
            .not_saved_message()
            .contains("one more \"old\" in their name"));
    }

    #[test]
    fn a_rename_never_replaces_what_is_there() {
        let temp = tempfile::tempdir().unwrap();
        let folder = PinnedFolder::open(temp.path()).unwrap();
        let from = temp.path().join("a.old.md");
        let to = temp.path().join("a.old.old.md");
        std::fs::write(&from, "newer\n").unwrap();
        std::fs::write(&to, "older\n").unwrap();
        let error = rename_entry_no_replace(&folder, "a.old.md", "a.old.old.md").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "newer\n");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "older\n");
        // A temp copy never takes an existing name either.
        assert!(write_new_copy(&to, b"x", None, false).is_err());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "older\n");
        // A new name is always a plain name in the same folder.
        assert_eq!(
            rename_entry_no_replace(&folder, "a.old.md", r"..\escaped.md")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        rename_entry_no_replace(&folder, "a.old.md", "moved.md").unwrap();
        assert_eq!(
            std::fs::read_to_string(temp.path().join("moved.md")).unwrap(),
            "newer\n"
        );
    }

    /// V6: while a chain moves, its folder is held: it can't be renamed away
    /// (and swapped for a link) until the handle is let go.
    #[cfg(windows)]
    #[test]
    fn the_chain_folder_is_held_while_the_chain_moves() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("notas.md");
        std::fs::write(&target, "now\n").unwrap();
        let plan = next_to(&target).unwrap();
        assert!(std::fs::rename(&folder, temp.path().join("moved")).is_err());
        let name = plan.temp_name();
        plan.keep(&name, b"before\n", None).unwrap();
        drop(plan);
        std::fs::rename(&folder, temp.path().join("moved")).unwrap();
        assert_eq!(
            std::fs::read_to_string(temp.path().join("moved").join("notas.old.md")).unwrap(),
            "before\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_link_in_the_chain_is_never_moved() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("notas.md");
        std::fs::write(&target, "now\n").unwrap();
        let elsewhere = temp.path().join("elsewhere.md");
        std::fs::write(&elsewhere, "not yours\n").unwrap();
        let link = temp.path().join("notas.old.md");
        if std::os::windows::fs::symlink_file(&elsewhere, &link).is_err() {
            return; // Creating symbolic links needs Developer Mode or admin.
        }
        assert!(matches!(
            next_to(&target).unwrap_err(),
            OldCopyError::NotPlain(_)
        ));
        let folder = PinnedFolder::open(temp.path()).unwrap();
        assert_eq!(
            rename_entry_no_replace(&folder, "notas.old.md", "moved.md")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(std::fs::symlink_metadata(&link).is_ok());
    }

    #[test]
    fn the_chain_stops_where_windows_can_no_longer_name_a_copy() {
        let temp = tempfile::tempdir().unwrap();
        // 230 + ".md": the sixth ".old" would pass 255 characters.
        let name = format!("{}.md", "n".repeat(230));
        let target = temp.path().join(&name);
        std::fs::write(&target, "now\n").unwrap();
        for depth in 1..=5 {
            let old = old_copy_name(&name, depth);
            assert!(fits_in_a_name(&old));
            std::fs::write(temp.path().join(old), "old\n").unwrap();
        }
        assert!(!fits_in_a_name(&old_copy_name(&name, 6)));
        let error = next_to(&target).unwrap_err();
        assert!(
            matches!(error, OldCopyError::ChainTooLong(ref oldest) if *oldest == old_copy_name(&name, 5))
        );
    }

    /// V4: a name of 252 to 255 characters leaves no room for ".old". The
    /// refusal says so, and never names the file itself as its oldest copy.
    #[test]
    fn a_name_with_no_room_for_old_is_refused_as_too_long() {
        let temp = tempfile::tempdir().unwrap();
        for length in [252usize, 255] {
            let name = format!("{}.md", "n".repeat(length - 3));
            assert_eq!(name.len(), length);
            assert!(!name_leaves_room_for_old_copy(&name));
            let target = temp.path().join(&name);
            std::fs::write(&target, "now\n").unwrap();
            let error = next_to(&target).unwrap_err();
            assert!(matches!(error, OldCopyError::NameTooLong), "{error:?}");
            let message = error.not_saved_message();
            assert!(message.contains("name is too long"), "{message}");
            assert!(!message.contains(&name), "{message}");
        }
        assert!(name_leaves_room_for_old_copy(&format!(
            "{}.md",
            "n".repeat(248)
        )));
    }

    /// V5: a temporary copy left by a save cut short is kept when it is the
    /// only copy of the text from before, and removed otherwise.
    #[test]
    fn a_leftover_temp_copy_joins_the_chain_when_it_is_the_only_copy() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let folder = temp.path().join("person");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("notas.md");
        std::fs::write(&target, "torn te").unwrap();
        let before = blake3::hash(b"before\n").to_hex().to_string();
        for place in [CopyPlace::NextToFile, CopyPlace::AppFolder] {
            let chain = chain_folder(&target, place, &data).unwrap();
            std::fs::create_dir_all(&chain).unwrap();
            std::fs::write(chain.join("notas.old.md"), "older\n").unwrap();
            let leftover = format!("{TEMP_COPY_MARK}1-2.tmp");
            std::fs::write(chain.join(&leftover), "before\n").unwrap();
            settle_temp_copy(&target, place, &data, &leftover, &before, false).unwrap();
            assert!(!chain.join(&leftover).exists(), "{place:?}");
            assert_eq!(
                std::fs::read_to_string(chain.join("notas.old.md")).unwrap(),
                "before\n",
                "{place:?}"
            );
            assert_eq!(
                std::fs::read_to_string(chain.join("notas.old.old.md")).unwrap(),
                "older\n"
            );
            // A copy cut short, or one the file still holds, goes.
            std::fs::write(chain.join(&leftover), "befo").unwrap();
            settle_temp_copy(&target, place, &data, &leftover, &before, false).unwrap();
            assert!(!chain.join(&leftover).exists());
            std::fs::write(chain.join(&leftover), "before\n").unwrap();
            settle_temp_copy(&target, place, &data, &leftover, &before, true).unwrap();
            assert!(!chain.join(&leftover).exists());
            assert_eq!(listed(&chain, "notas.md").len(), 2, "{place:?}");
        }
    }

    /// V3: an old copy next to the file keeps the file's permissions, and
    /// every old copy keeps its download mark.
    #[cfg(windows)]
    #[test]
    fn an_old_copy_keeps_the_permissions_and_download_mark_of_the_file() {
        use std::process::{Command, Stdio};
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let folder = temp.path().join("person");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("notas.md");
        std::fs::write(&target, "before\n").unwrap();
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        let stream = format!("{}:Zone.Identifier", target.display());
        if std::fs::write(&stream, mark).is_err() {
            return; // Not NTFS.
        }
        // An explicit entry: Guests may not write this file.
        let denied = Command::new("icacls")
            .arg(&target)
            .arg("/deny")
            .arg("*S-1-5-32-546:(W)")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        let dacl = |path: &Path| {
            let file = std::fs::OpenOptions::new().read(true).open(path).unwrap();
            permission_list(&file).unwrap()
        };
        for place in [CopyPlace::NextToFile, CopyPlace::AppFolder] {
            let mut handle = open_in_place(&target).unwrap();
            let bytes = handle.read_all(1024).unwrap();
            let plan = OldCopyPlan::prepare(&target, place, &data).unwrap();
            let name = plan.temp_name();
            plan.keep(
                &name,
                &bytes,
                Some(CopySource {
                    path: &target,
                    file: handle.file(),
                }),
            )
            .unwrap();
            let copy = plan.newest_path();
            drop(plan);
            drop(handle);
            assert_eq!(
                std::fs::read_to_string(format!("{}:Zone.Identifier", copy.display())).unwrap(),
                mark,
                "{place:?}"
            );
            // The first cell holds the descriptor's header (its revision and
            // control bits, which Windows sets itself); the rest is the list.
            let list = |path: &Path| dacl(path).map(|cells| cells[1..].to_vec());
            if denied && place == CopyPlace::NextToFile {
                assert_eq!(list(&copy), list(&target), "the permissions came along");
            }
            if denied && place == CopyPlace::AppFolder {
                assert_ne!(
                    list(&copy),
                    list(&target),
                    "Code Hangar's folder keeps its own"
                );
            }
        }
        let _ = Command::new("icacls")
            .arg(&target)
            .arg("/reset")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[test]
    fn replaces_the_exact_bytes_and_shortens_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("note.md");
        std::fs::write(&target, "a much longer first version\r\n").unwrap();
        let mut handle = open_in_place(&target).unwrap();
        assert_eq!(handle.link_count, 1);
        assert_eq!(
            handle.read_all(1024).unwrap(),
            b"a much longer first version\r\n"
        );
        handle.replace_contents(b"\xEF\xBB\xBFshort\r\n").unwrap();
        assert_eq!(handle.read_all(1024).unwrap(), b"\xEF\xBB\xBFshort\r\n");
        drop(handle);
        assert_eq!(std::fs::read(&target).unwrap(), b"\xEF\xBB\xBFshort\r\n");
    }

    #[test]
    fn read_all_refuses_a_file_above_the_limit() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("big.txt");
        std::fs::write(&target, vec![b'x'; 65]).unwrap();
        let mut handle = open_in_place(&target).unwrap();
        assert_eq!(
            handle.read_all(64).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(handle.read_all(65).unwrap().len(), 65);
    }

    #[test]
    fn a_read_only_file_is_refused_before_it_is_opened_for_writing() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("locked.md");
        std::fs::write(&target, "keep\n").unwrap();
        let mut permissions = std::fs::metadata(&target).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&target, permissions.clone()).unwrap();
        let error = open_in_place(&target).err().expect("read-only refused");
        assert!(matches!(error, InPlaceOpenError::ReadOnly), "{error:?}");
        assert!(error.not_saved_message().contains("marked read-only"));
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&target, permissions).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep\n");
    }

    #[test]
    fn a_folder_is_not_a_file_to_write() {
        let temp = tempfile::tempdir().unwrap();
        let error = open_in_place(temp.path()).err().expect("folder refused");
        assert!(
            matches!(error, InPlaceOpenError::NotPlainLocalFile(_)),
            "{error:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_app_is_writing_is_refused_as_in_use() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("held.md");
        std::fs::write(&target, "held\n").unwrap();
        let held = std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .unwrap();
        let error = open_in_place(&target).err().expect("held file refused");
        assert!(matches!(error, InPlaceOpenError::InUse), "{error:?}");
        assert!(error.not_saved_message().contains("another app"));
        drop(held);
        assert!(open_in_place(&target).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn while_open_nobody_else_can_write_or_delete_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("bound.md");
        std::fs::write(&target, "bound\n").unwrap();
        let handle = open_in_place(&target).unwrap();
        assert!(std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .is_err());
        assert!(std::fs::remove_file(&target).is_err());
        // Readers are still let in.
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "bound\n");
        drop(handle);
    }

    #[test]
    fn a_hard_link_is_written_under_every_name() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("AGENTS.md");
        let second = temp.path().join("CLAUDE.md");
        std::fs::write(&first, "old\n").unwrap();
        std::fs::hard_link(&first, &second).unwrap();
        let mut handle = open_in_place(&first).unwrap();
        assert_eq!(handle.link_count, 2);
        handle.replace_contents(b"new\n").unwrap();
        drop(handle);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "new\n");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "new\n");
        let identity = hangar_fs::inspect_path_identity(&second);
        if let Some(count) = identity.link_count {
            assert_eq!(count, 2);
        }
    }

    #[cfg(windows)]
    #[test]
    fn every_name_of_a_hard_linked_file_is_listed_in_its_real_spelling() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.md");
        let other = temp.path().join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        let second = other.join("second.md");
        std::fs::write(&first, "shared\n").unwrap();
        std::fs::hard_link(&first, &second).unwrap();
        let handle = open_in_place(&first).unwrap();
        let comparable = |path: &Path| {
            let long = std::fs::canonicalize(path).unwrap();
            strip_verbatim_drive_prefix(long)
                .to_string_lossy()
                .to_lowercase()
        };
        let mut names: Vec<String> = handle
            .names()
            .unwrap()
            .iter()
            .map(|name| name.to_string_lossy().to_lowercase())
            .collect();
        names.sort();
        let mut expected = vec![comparable(&first), comparable(&second)];
        expected.sort();
        assert_eq!(names, expected);
        // A file with one name lists just that name.
        let single = temp.path().join("single.md");
        std::fs::write(&single, "one\n").unwrap();
        let handle = open_in_place(&single).unwrap();
        assert_eq!(handle.names().unwrap().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn the_download_mark_stream_survives_an_in_place_write() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("downloaded.md");
        std::fs::write(&target, "old\n").unwrap();
        let stream = format!("{}:Zone.Identifier", target.display());
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        if std::fs::write(&stream, mark).is_err() {
            // A file system without alternate data streams (not NTFS).
            return;
        }
        let mut handle = open_in_place(&target).unwrap();
        handle.replace_contents(b"new text\n").unwrap();
        drop(handle);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new text\n");
        assert_eq!(std::fs::read_to_string(&stream).unwrap(), mark);
    }

    #[cfg(windows)]
    #[test]
    fn identity_matches_the_inspected_identity() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("same.md");
        std::fs::write(&target, "same\n").unwrap();
        let identity = hangar_fs::inspect_path_identity(&target);
        let handle = open_in_place(&target).unwrap();
        assert_eq!(
            identity.volume_id.as_deref(),
            Some(handle.volume_id.as_str())
        );
        assert_eq!(identity.inode_key.as_deref(), Some(handle.file_id.as_str()));
    }

    /// The ways one path gets typed: lower-case drive letter and folders,
    /// `/` separators.
    #[cfg(windows)]
    fn other_spellings(target: &Path) -> Vec<PathBuf> {
        let text = target.to_string_lossy().to_string();
        let name = target.file_name().unwrap().to_string_lossy().to_string();
        let folder = target.parent().unwrap().to_string_lossy().to_string();
        vec![
            PathBuf::from(format!("{}{}", text[..1].to_ascii_lowercase(), &text[1..])),
            PathBuf::from(text.replace('\\', "/")),
            PathBuf::from(format!(r"{}\{name}", folder.to_uppercase())),
        ]
    }

    #[cfg(windows)]
    #[test]
    fn the_exact_case_spelling_is_one_whichever_way_the_path_is_typed() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("Dev").join("lx");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("Notas.md");
        std::fs::write(&target, "x\n").unwrap();
        let real = exact_case_spelling(&target);
        assert!(!real.starts_with(r"\\?\"), "{real}");
        assert!(real.ends_with(r"Dev\lx\Notas.md"), "{real}");
        for typed in other_spellings(&target) {
            assert_eq!(exact_case_spelling(&typed), real, "{}", typed.display());
        }
        // A file that doesn't exist yet: its folder's stored spelling.
        let new = folder.join("Nuevo.md");
        for typed in other_spellings(&new) {
            assert_eq!(
                exact_case_spelling(&typed),
                exact_case_spelling(&new),
                "{}",
                typed.display()
            );
        }
    }

    /// A real folder that tells letter case apart, when this PC can make one
    /// (it needs the Windows Subsystem for Linux feature).
    #[cfg(windows)]
    #[test]
    fn in_a_case_sensitive_folder_every_spelling_shares_one_chain_and_key() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("lx");
        std::fs::create_dir_all(&folder).unwrap();
        let made = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&folder)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !made || !exact_case_path(&folder.join("Notas.md")) {
            eprintln!("skipped: this PC can't make a case-sensitive folder");
            return;
        }
        let target = folder.join("Notas.md");
        std::fs::write(&target, "x\n").unwrap();
        let data = temp.path().join("data");
        let chain = chain_folder(&target, CopyPlace::AppFolder, &data).unwrap();
        let key = crate::standalone_doc::key_text(&target);
        for typed in other_spellings(&target) {
            assert_eq!(
                chain_folder(&typed, CopyPlace::AppFolder, &data).unwrap(),
                chain,
                "{}",
                typed.display()
            );
            assert_eq!(
                crate::standalone_doc::key_text(&typed),
                key,
                "{}",
                typed.display()
            );
        }
    }
}
