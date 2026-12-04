//! Local-only exports from IPC. A page may supply a destination without opening a Windows
//! Save dialog, so the backend must prove the destination before writing any bytes.

use hangar_core::ExportResult;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(crate) fn write_new_local_export(
    requested: &str,
    bytes: &[u8],
    label: &str,
) -> Result<ExportResult, String> {
    write_new_local_export_with(requested, bytes, label, confirm_export)
}

fn write_new_local_export_with<C>(
    requested: &str,
    bytes: &[u8],
    label: &str,
    confirm: C,
) -> Result<ExportResult, String>
where
    C: FnOnce(&Path, &str, usize, &str) -> Result<bool, String>,
{
    let (path, parent_identity) = checked_new_export_path(requested)?;
    let digest = blake3::hash(bytes).to_hex().to_string();
    if !confirm(&path, label, bytes.len(), &digest)? {
        return Err("Export cancelled in Windows. Nothing was written.".into());
    }
    let (rechecked, current_parent) = checked_new_export_path(requested)?;
    if rechecked != path || current_parent != parent_identity {
        return Err(
            "The export folder changed while Windows asked for confirmation. Nothing was written."
                .into(),
        );
    }
    #[cfg(windows)]
    let _pinned_parent = pin_export_parent(
        path.parent()
            .ok_or_else(|| "The export has no local parent folder.".to_string())?,
        &parent_identity,
    )?;
    // create_new is atomic with respect to an existing final entry. Never overwrite a
    // file that the person or another process placed here while the dialog was open.
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut file = options.open(&path)
        .map_err(|error| format!("Could not create a new support file at that location ({error}). Choose an unused filename; nothing was overwritten."))?;
    #[cfg(windows)]
    verify_open_export_handle(&file, &path, &parent_identity)?;
    file.write_all(bytes).map_err(|error| {
        format!(
            "Could not finish the export ({error}). A partial file may remain at {}.",
            path.display()
        )
    })?;
    file.sync_all().map_err(|error| {
        format!(
            "Could not verify the exported file was saved ({error}). Check {} before using it.",
            path.display()
        )
    })?;
    file.seek(SeekFrom::Start(0)).map_err(|error| {
        format!(
            "Could not verify the exported file ({error}). Check {} before using it.",
            path.display()
        )
    })?;
    let mut reread = Vec::with_capacity(bytes.len());
    file.read_to_end(&mut reread).map_err(|error| {
        format!(
            "Could not verify the exported file ({error}). Check {} before using it.",
            path.display()
        )
    })?;
    if reread != bytes {
        return Err(format!(
            "The exported file did not match the approved report. Check {} before using it.",
            path.display()
        ));
    }
    Ok(ExportResult {
        path: path.to_string_lossy().to_string(),
        bytes_written: bytes.len() as u64,
    })
}

/// Keep the approved folder open without delete sharing until the export handle is closed.
/// A concurrent rename/junction swap cannot silently redirect the pathname create.
#[cfg(windows)]
fn pin_export_parent(
    parent: &Path,
    expected: &hangar_core::FileIdentity,
) -> Result<std::fs::File, String> {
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

    super::validate_external_local_drive(parent)
        .map_err(|_| "The export folder is no longer on a direct local drive.".to_string())?;
    hangar_fs::validate_local_scan_root(parent)
        .map_err(|_| "The export folder changed or became redirected.".to_string())?;
    let mut options = OpenOptions::new();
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
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        );
    let pinned = options.open(parent).map_err(|_| {
        "The export folder could not be held safely. Nothing was written.".to_string()
    })?;
    if !pinned.metadata().is_ok_and(|metadata| metadata.is_dir())
        || hangar_fs::inspect_path_identity(parent).folder_identity() != *expected
    {
        return Err("The export folder changed. Nothing was written.".into());
    }
    Ok(pinned)
}

/// A parent might be replaced between pathname validation and CreateFile. Inspect the opened
/// handle before writing the payload so a redirect cannot receive report contents.
#[cfg(windows)]
fn verify_open_export_handle(
    file: &std::fs::File,
    expected: &Path,
    parent_identity: &hangar_core::FileIdentity,
) -> Result<(), String> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
    };

    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0
        || parent_identity.volume_id.as_deref() != Some(&info.dwVolumeSerialNumber.to_string())
    {
        return Err("The new export file is no longer on the approved local drive. No report bytes were written; an empty file may remain.".into());
    }
    let mut buffer = vec![0_u16; 32_768];
    let length =
        unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0) }
            as usize;
    if length == 0 || length >= buffer.len() {
        return Err("Windows could not verify the new export file's destination. No report bytes were written; an empty file may remain.".into());
    }
    let actual = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
    if super::validate_external_local_drive(&actual).is_err()
        || !super::same_local_path(&actual.to_string_lossy(), &expected.to_string_lossy())
    {
        return Err("The new export file opened somewhere other than the approved location. No report bytes were written; an empty file may remain.".into());
    }
    Ok(())
}

fn checked_new_export_path(
    requested: &str,
) -> Result<(PathBuf, hangar_core::FileIdentity), String> {
    if requested.trim().is_empty() {
        return Err("Choose a local filename for the export.".into());
    }
    let raw = PathBuf::from(requested);
    if !raw.is_absolute()
        || raw
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("Choose an absolute local filename without '..'. Nothing was written.".into());
    }
    #[cfg(windows)]
    super::validate_external_local_drive(&raw).map_err(|_| {
        "Choose a direct local drive, not a network or mapped drive. Nothing was written."
            .to_string()
    })?;
    hangar_fs::validate_local_content_ancestors(&raw).map_err(|_| {
        "The export folder is linked, online-only or inaccessible. Nothing was written.".to_string()
    })?;
    let path = super::standalone_doc::plain_spelling(raw)?;
    #[cfg(windows)]
    super::validate_external_local_drive(&path)
        .map_err(|_| "Choose a direct local drive. Nothing was written.".to_string())?;
    let parent = path
        .parent()
        .ok_or_else(|| "Choose a file inside a local folder.".to_string())?;
    hangar_fs::validate_local_scan_root(parent).map_err(|_| {
        "The export folder is linked, online-only or inaccessible. Nothing was written.".to_string()
    })?;
    // Which folder, not when something in it last changed: a download finishing in
    // the same folder while Windows asks must not cancel the export.
    let parent_identity = hangar_fs::inspect_path_identity(parent).folder_identity();
    if parent_identity.inaccessible || parent_identity.is_reparse {
        return Err("The export folder could not be verified. Nothing was written.".into());
    }
    #[cfg(windows)]
    if parent_identity.volume_id.is_none() || parent_identity.inode_key.is_none() {
        return Err(
            "The export folder identity could not be verified. Nothing was written.".into(),
        );
    }
    match fs::symlink_metadata(&path) {
        Ok(_) => return Err(
            "A file with that name already exists. Choose a new filename; nothing was overwritten."
                .into(),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err("The export filename could not be checked. Nothing was written.".into())
        }
    }
    Ok((path, parent_identity))
}

/// Who chose this place, as the export question says it: the person, or the AI app (named,
/// when known) that asked for the file.
#[cfg(windows)]
fn export_asker_text() -> String {
    if !hangar_core::ai_caused_questions() {
        return "Choose Yes only if you just picked this place in Code Hangar.".to_string();
    }
    let app = ai_asker_label();
    format!("{app} asked to save this file; you didn't pick this place. Choose Yes only if you want it saved there.")
}

/// The AI app that caused the Windows question being written, as the question names it:
/// "<name> (an AI app connected to Code Hangar)", or "An AI app connected to Code Hangar"
/// when its name isn't known. Every question an AI app causes names it this way.
pub(crate) fn ai_asker_label() -> String {
    hangar_core::ai_causing_app()
        .map(|name| name.trim().chars().take(60).collect::<String>())
        .filter(|name| !name.is_empty())
        .map(|name| {
            format!(
                "{} (an AI app connected to Code Hangar)",
                dialog_safe_text(&name)
            )
        })
        .unwrap_or_else(|| "An AI app connected to Code Hangar".to_string())
}

#[cfg(windows)]
pub(crate) fn confirm_export(
    path: &Path,
    label: &str,
    bytes: usize,
    digest: &str,
) -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing was written.".to_string()
    })?;
    // The digest stays bound by the caller; the person reads where the file goes and its size.
    let _ = digest;
    // An AI app chose where the file goes and when this question appears: it says so, and a
    // quick Yes is asked again (hangar_core::guarded_yes).
    let who = export_asker_text();
    hangar_core::guarded_yes(|asked_again| {
        let again = if asked_again {
            format!("{}\n\n", hangar_core::QUICK_YES_AGAIN)
        } else {
            String::new()
        };
        let message = format!(
            "{again}Save this {} as a new file?\n\nWhere: {}\nSize: {}\n\nIt may include details about your projects or this PC. Code Hangar never overwrites a file that's already there.\n\n{who} No saves nothing.",
            dialog_safe_text(label),
            dialog_safe_text(&path.to_string_lossy()),
            crate::format_bytes_for_message(bytes as u64),
        );
        crate::native_question::ask_yes_no("Code Hangar: save this file?", &message)?.ok_or_else(
            || "Windows could not show the export confirmation. Nothing was written.".to_string(),
        )
    })
}

#[cfg(not(windows))]
fn confirm_export(
    _path: &Path,
    _label: &str,
    _bytes: usize,
    _digest: &str,
) -> Result<bool, String> {
    Err("Local export requires native Windows confirmation. Nothing was written.".into())
}

fn dialog_safe_text(value: &str) -> String {
    value.chars().map(|character| {
        if character.is_control() || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}') {
            format!("\\u{{{:04x}}}", character as u32)
        } else { character.to_string() }
    }).collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn an_export_an_ai_app_asked_for_names_the_app() {
        assert!(export_asker_text().contains("you just picked this place"));
        let _ai = hangar_core::AiCausedQuestions::begin_for_app("Cursor\r\n");
        let text = export_asker_text();
        assert!(
            text.starts_with("Cursor (an AI app connected to Code Hangar) asked"),
            "{text}"
        );
        assert!(!text.contains("you just picked"), "{text}");
    }

    #[test]
    fn refusing_export_creates_no_file_and_yes_writes_only_new_file() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("support.json");
        let calls = Cell::new(0);
        let requested = target.to_string_lossy();
        let refused =
            write_new_local_export_with(&requested, b"private", "diagnostics", |_, _, _, _| {
                calls.set(calls.get() + 1);
                Ok(false)
            });
        assert!(refused.unwrap_err().contains("cancelled"));
        assert_eq!(calls.get(), 1);
        assert!(!target.exists());
        let saved = write_new_local_export_with(
            &requested,
            b"private",
            "diagnostics",
            |shown, label, size, digest| {
                assert_eq!(shown, target);
                assert_eq!(label, "diagnostics");
                assert_eq!(size, 7);
                assert_eq!(digest, blake3::hash(b"private").to_hex().to_string());
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(saved.bytes_written, 7);
        assert_eq!(fs::read(&target).unwrap(), b"private");
        assert!(write_new_local_export_with(
            &requested,
            b"replacement",
            "diagnostics",
            |_, _, _, _| Ok(true)
        )
        .is_err());
        assert_eq!(fs::read(&target).unwrap(), b"private");
    }

    #[test]
    fn exporter_refuses_unc_before_probe_and_rechecks_parent_identity() {
        assert!(checked_new_export_path(r"\\server\share\support.json").is_err());
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("support.json");
        let requested = target.to_string_lossy();
        let result = write_new_local_export_with(&requested, b"data", "report", |_, _, _, _| {
            fs::remove_dir(root.path()).unwrap();
            fs::create_dir(root.path()).unwrap();
            Ok(true)
        });
        assert!(result.is_err());
        assert!(!target.exists());
    }
}

#[cfg(test)]
mod asker_tests {
    /// Every Windows question an AI app causes names it, the same way, on every platform.
    #[test]
    fn every_ai_caused_question_names_the_app() {
        assert_eq!(
            super::ai_asker_label(),
            "An AI app connected to Code Hangar"
        );
        let _ai = hangar_core::AiCausedQuestions::begin_for_app("Cursor\u{202E}");
        assert_eq!(
            super::ai_asker_label(),
            "Cursor\\u{202e} (an AI app connected to Code Hangar)"
        );
        for source in [
            include_str!("controlled_checks.rs"),
            include_str!("cli_shortcut.rs"),
            include_str!("external_open_confirmation.rs"),
            include_str!("ai_assist.rs"),
        ] {
            assert!(source.contains("ai_asker_label()"));
            assert!(!source.contains(concat!("\"An AI app connected", " to Code Hangar asked")));
        }
    }
}
