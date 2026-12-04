//! What a folder or file was, so a restore can make it that again.
//!
//! A move removes the folders it emptied. Before it removes one it records,
//! through the exact handle it removes it with, the folder's security
//! descriptor (owner, group and permission list with its protected flag), its
//! basic attributes and its case-sensitivity flag. A restore that has to
//! create that same folder again creates it with that descriptor, sets the
//! case flag before anything is put inside it, and checks the result. The
//! same descriptor capture serves the return copy of a stopped move, which
//! creates the copy with the held file's own descriptor.
//!
//! The record holds no times and nothing else that changes on its own, so the
//! same folder always yields the same record.
//!
//! The audit list (SACL) is not recorded: reading it needs a privilege a
//! standard user doesn't hold, and Code Hangar never asks for it for a move.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The record format. A record of another version is not used (the folder is
/// then recreated as before, inheriting from its parent).
const DIRECTORY_METADATA_VERSION: u32 = 1;

/// Attributes a restore gives back: read-only, hidden, system, archive and
/// not-content-indexed. Compression and encryption need their own calls and
/// are left to the folder they are created in, as before.
#[cfg(windows)]
pub(crate) const RESTORABLE_ATTRIBUTES: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x2000;

/// An object's owner, group and permission list, each as an SDDL fragment
/// (`O:…`, `G:…`, `D:…`). `dacl` is `None` when the object had no permission
/// list to give back (no ACL support, or a NULL list): it is then created as
/// before, taking what its parent gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ObjectSecurity {
    #[serde(default)]
    pub(crate) owner: Option<String>,
    #[serde(default)]
    pub(crate) group: Option<String>,
    #[serde(default)]
    pub(crate) dacl: Option<String>,
}

/// What one removed folder was. Every field is optional: a fact that couldn't
/// be read is not restored, and the folder keeps what Windows gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DirectoryMetadata {
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) security: ObjectSecurity,
    #[serde(default)]
    pub(crate) attributes: Option<u32>,
    #[serde(default)]
    pub(crate) case_sensitive: Option<bool>,
}

impl DirectoryMetadata {
    /// Read through an open directory handle (READ_CONTROL and
    /// FILE_READ_ATTRIBUTES are enough).
    ///
    /// A folder whose recorded descriptor would not let this user do what a
    /// restore does with it (see `capture_directory_security`) gets an EMPTY
    /// record: nothing about it is given back and it is recreated exactly as
    /// before recording existed, inheriting from its parent. Its attributes
    /// and case flag are left out with it, so the restore never needs a right
    /// on it that a plain inheriting folder might not give.
    pub(crate) fn capture(file: &File) -> Self {
        let Some(security) = capture_directory_security(file) else {
            return Self {
                version: DIRECTORY_METADATA_VERSION,
                ..Self::default()
            };
        };
        Self {
            version: DIRECTORY_METADATA_VERSION,
            security,
            attributes: read_attributes(file).ok(),
            case_sensitive: read_case_sensitive(file),
        }
    }

    pub(crate) fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub(crate) fn from_json(text: &str) -> Option<Self> {
        let parsed = serde_json::from_str::<Self>(text).ok()?;
        (parsed.version == DIRECTORY_METADATA_VERSION).then_some(parsed)
    }

    /// Nothing to give back: the folder is created exactly as before.
    pub(crate) fn is_empty(&self) -> bool {
        self.security.dacl.is_none() && self.attributes.is_none() && self.case_sensitive.is_none()
    }

    /// The folder's permission list is protected (`D:P…`): it doesn't take
    /// permissions from the folder it is in. Someone made it so on purpose,
    /// typically to keep it private.
    pub(crate) fn has_protected_dacl(&self) -> bool {
        self.security
            .dacl
            .as_deref()
            .and_then(|dacl| dacl.strip_prefix("D:"))
            .map(|rest| rest.split('(').next().unwrap_or("").contains('P'))
            .unwrap_or(false)
    }

    /// Whether a folder created from this record NOW would still let this
    /// process do everything a restore does with it: the same AccessCheck the
    /// move made when it recorded the folder (`capture_directory_security`),
    /// run again for the current token and, when elevated, its linked limited
    /// token. A record can stop working after it was written (group
    /// membership changed, a record from a build that checked only the
    /// elevated token, a record of an unrelated folder), and applying it
    /// would leave a folder nothing can be put into. A record without owner,
    /// group and permission list can't be checked and is not used.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn still_usable(&self) -> bool {
        #[cfg(windows)]
        {
            platform::recorded_security_usable(&self.security)
        }
        #[cfg(not(windows))]
        {
            // Off Windows no record is ever applied.
            true
        }
    }
}

/// The folders one move removed, by the exact path it removed them at.
#[derive(Debug, Clone, Default)]
pub(crate) struct RecordedDirectories {
    directories: Vec<(PathBuf, DirectoryMetadata)>,
}

impl RecordedDirectories {
    pub(crate) fn none() -> Self {
        Self::default()
    }

    /// From records made just now (not read from the journal). An empty
    /// record is left out, so that folder is created as before.
    pub(crate) fn from_records(records: Vec<(PathBuf, DirectoryMetadata)>) -> Self {
        Self {
            directories: records
                .into_iter()
                .filter(|(_, metadata)| !metadata.is_empty())
                .collect(),
        }
    }

    /// From journal rows `(from_path, directory_metadata)`. A row whose record
    /// can't be read is left out, so that folder is recreated as before.
    pub(crate) fn from_journal(rows: Vec<(String, String)>) -> Self {
        let directories = rows
            .into_iter()
            .filter_map(|(path, json)| {
                let metadata = DirectoryMetadata::from_json(&json)?;
                (!metadata.is_empty()).then(|| (PathBuf::from(path), metadata))
            })
            .collect();
        Self { directories }
    }

    /// The record for exactly this path. The latest record wins when a path
    /// appears twice.
    pub(crate) fn get(&self, path: &Path) -> Option<&DirectoryMetadata> {
        self.directories
            .iter()
            .rev()
            .find(|(recorded, _)| recorded == path)
            .map(|(_, metadata)| metadata)
    }

    /// No folder to give back: creating with this is exactly creating with
    /// [`Self::none`].
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.directories.is_empty()
    }

    /// The records for the folders above `destination` (a file about to be
    /// put back exactly where `entry_operation` moved it from). For each
    /// folder, ONLY the most recent folder-removal row at exactly that path
    /// (any operation, any status) is looked at, and it is used only when:
    ///
    /// - it is `done`: the folder really was removed then. A later `pending`
    ///   row (a removal that never completed), `failed` row, or any other
    ///   later row means the folder existed again AFTER an older recorded
    ///   removal, so the older record may describe an earlier folder; then no
    ///   record is used.
    /// - it holds a non-empty record (a NULL or empty record, e.g. from a
    ///   delete that records nothing, means the last removal recorded nothing).
    /// - its operation is NOT OLDER than `entry_operation`, the move the entry
    ///   being put back came from. When that move ran, the entry's file was
    ///   inside the folder, so the folder existed then; a removal recorded by
    ///   an earlier operation removed an earlier folder at that path (which
    ///   someone made again before the move). The entry's own move, or a
    ///   later move that emptied the same folder after the entry left it, is
    ///   the one that removed the folder the entry lived in.
    ///
    /// Anything else gives no record: the folder is created exactly as cdbf31b
    /// created it, inheriting from its parent. Only folders a restore finds
    /// missing ever use a record (see `guard_directory_chain_recreating`), and
    /// every record is checked again before use ([`DirectoryMetadata::
    /// still_usable`]). One indexed point read per folder level
    /// (`idx_opitem_remove_dir_path`).
    pub(crate) fn load_for(
        conn: &rusqlite::Connection,
        destination: &Path,
        entry_operation: i64,
    ) -> rusqlite::Result<Self> {
        let mut statement = conn.prepare_cached(
            "SELECT from_path, operation_id, status, directory_metadata FROM operation_item
             WHERE action = 'remove_dir' AND from_path = ?1
             ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = Vec::new();
        // The same depth bound as the restore's own folder chain.
        for folder in destination.ancestors().skip(1).take(256) {
            if folder.as_os_str().is_empty() {
                break;
            }
            let key = folder.to_string_lossy();
            let latest = statement
                .query_row([key.as_ref()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            if let Some((path, Some(operation), Some(status), Some(json))) = latest {
                if status == "done" && operation >= entry_operation {
                    rows.push((path, json));
                }
            }
        }
        Ok(Self::from_journal(rows))
    }
}

/// Whether a move may record a folder's descriptor, from the AccessCheck of
/// each token a later restore may run with:
///
/// - the process's own token (`own`);
/// - when the process runs elevated with a split token, ALSO the linked
///   limited token. A folder that only Administrators may add to passes the
///   elevated check, but the same person's ordinary, unelevated Code Hangar
///   would then fail to put anything back into a folder recreated exactly,
///   where recreating it inheriting (as before recording existed) succeeded.
///
/// Recorded only when every check that applies says yes. An error, or an
/// elevated token whose linked token can't be read, records nothing: the
/// folder is then recreated as before.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn record_decision(own: io::Result<bool>, linked: LinkedTokenCheck) -> bool {
    let linked_allows = match linked {
        LinkedTokenCheck::NotElevated => true,
        LinkedTokenCheck::Linked(result) => matches!(result, Ok(true)),
        LinkedTokenCheck::Unavailable => false,
    };
    matches!(own, Ok(true)) && linked_allows
}

/// The second check [`record_decision`] needs when the process is elevated.
#[derive(Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum LinkedTokenCheck {
    /// Not running with an elevated split token (a standard user, the limited
    /// half itself, or UAC off): the process's own token is the one a restore
    /// runs with.
    NotElevated,
    /// Elevated: the AccessCheck of the linked limited token.
    Linked(io::Result<bool>),
    /// Elevated, but the elevation type or the linked token couldn't be read.
    Unavailable,
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW,
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetKernelObjectSecurity, GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION,
        GROUP_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        SECURITY_ATTRIBUTES,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandleEx, SetFileInformationByHandle, FILE_BASIC_INFO,
    };

    /// FILE_INFO_BY_HANDLE_CLASS::FileCaseSensitiveInfo and its one flag.
    const FILE_CASE_SENSITIVE_INFO: i32 = 23;
    const FILE_CS_FLAG_CASE_SENSITIVE_DIR: u32 = 0x1;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    /// What FileBasicInfo may set (FILE_ATTRIBUTE_VALID_SET_FLAGS).
    const FILE_ATTRIBUTE_VALID_SET_FLAGS: u32 = 0x31a7;
    const ERROR_INVALID_OWNER: i32 = 1307;
    const ERROR_INVALID_PRIMARY_GROUP: i32 = 1308;
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

    pub(crate) struct LocalDescriptor(*mut core::ffi::c_void);

    impl Drop for LocalDescriptor {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from a LocalAlloc-family Windows API.
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn descriptor_from_sddl(sddl: &str) -> io::Result<LocalDescriptor> {
        use std::os::windows::ffi::OsStrExt;
        if sddl.is_empty() || sddl.len() > 64 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the recorded security descriptor is outside the supported bound",
            ));
        }
        let wide: Vec<u16> = std::ffi::OsStr::new(sddl)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `wide` is NUL terminated and `descriptor` is an out pointer.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(LocalDescriptor(descriptor))
    }

    fn read_descriptor(
        file: &File,
        information: OBJECT_SECURITY_INFORMATION,
    ) -> io::Result<Vec<u64>> {
        let handle = file.as_raw_handle() as _;
        let mut needed = 0_u32;
        // SAFETY: documented size query; no buffer is written.
        unsafe {
            GetKernelObjectSecurity(handle, information, std::ptr::null_mut(), 0, &mut needed);
        }
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64 cells keep the self-relative descriptor aligned.
        let mut descriptor = vec![0_u64; (needed as usize).div_ceil(8)];
        // SAFETY: `descriptor` holds at least `needed` writable bytes.
        if unsafe {
            GetKernelObjectSecurity(
                handle,
                information,
                descriptor.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(descriptor)
    }

    fn sddl_fragment(
        descriptor: &mut [u64],
        information: OBJECT_SECURITY_INFORMATION,
    ) -> io::Result<String> {
        let mut text = std::ptr::null_mut();
        let mut length = 0_u32;
        // SAFETY: the descriptor is live and self-relative; Windows allocates
        // a NUL-terminated string which LocalDescriptor releases below.
        if unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.as_mut_ptr().cast(),
                SDDL_REVISION_1,
                information,
                &mut text,
                &mut length,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let allocation = LocalDescriptor(text.cast());
        // The reported length counts the terminating NUL for some parts and not
        // for others (an owner-only conversion lost the SID's last digit when
        // it was trusted), so the string ends at its NUL, which lies at or
        // before index `length` either way.
        let mut units = 0usize;
        // SAFETY: the allocation is NUL terminated at or before index `length`.
        while units <= length as usize && unsafe { *text.add(units) } != 0 {
            units += 1;
        }
        // SAFETY: `units` UTF-16 units before the NUL are initialized.
        let value = String::from_utf16(unsafe { std::slice::from_raw_parts(text, units) })
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid SDDL"))?;
        drop(allocation);
        Ok(value)
    }

    /// Owner, group and a non-NULL permission list, each read on its own so a
    /// part that can't be read leaves only that part unrecorded.
    pub(crate) fn capture_security(file: &File) -> ObjectSecurity {
        match read_descriptor(
            file,
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
        ) {
            Ok(mut descriptor) => security_from_descriptor(&mut descriptor),
            Err(_) => ObjectSecurity::default(),
        }
    }

    /// What a restore needs this user to be able to do with a folder it
    /// recreates from a record, checked against the folder's recorded
    /// descriptor:
    ///
    /// - open it to walk the chain (`platform_open_directory` asks for
    ///   GENERIC_READ, i.e. FILE_GENERIC_READ, which includes READ_CONTROL,
    ///   needed again to prove the permission list);
    /// - put the restored file into it (FILE_ADD_FILE) and recreate its
    ///   subfolders (FILE_ADD_SUBDIRECTORY), reaching them through it
    ///   (FILE_TRAVERSE);
    /// - set its case flag and attributes (FILE_WRITE_ATTRIBUTES);
    /// - write the exact list again when Windows merged inherited entries into
    ///   it (WRITE_DAC);
    /// - remove it again, through its own handle, when the restore fails after
    ///   creating it (DELETE). A folder recreated with a list that denies this
    ///   would have to be given another list before it could be removed, and
    ///   if that removal then failed it would stay locked down with its
    ///   recorded permissions gone; such a record is not used, so that never
    ///   has to happen.
    ///
    /// The owner's implicit READ_CONTROL and WRITE_DAC are counted by
    /// AccessCheck itself, from the descriptor's own owner.
    const RECREATE_RIGHTS: u32 = 0x0012_0089 // FILE_GENERIC_READ
        | 0x0002 // FILE_ADD_FILE
        | 0x0004 // FILE_ADD_SUBDIRECTORY
        | 0x0020 // FILE_TRAVERSE
        | 0x0100 // FILE_WRITE_ATTRIBUTES
        | 0x0001_0000 // DELETE
        | 0x0004_0000; // WRITE_DAC

    /// Whether THIS process may later open the folder `folder` was created as
    /// for removal, exactly as a failed restore's undo opens it (GENERIC_READ
    /// and DELETE): GENERIC_READ from the folder's own list, and DELETE from
    /// it or FILE_DELETE_CHILD from `parent`'s. Checked with the process's
    /// own token, the one that would remove it. Anything that can't be
    /// established counts as "no".
    pub(crate) fn created_folder_removable(folder: &File, parent: &File) -> bool {
        const GENERIC_READ: u32 = 0x8000_0000;
        const DELETE: u32 = 0x0001_0000;
        const FILE_DELETE_CHILD: u32 = 0x0040;
        let parts =
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let Ok(mut own) = read_descriptor(folder, parts) else {
            return false;
        };
        let Ok(token) = own_impersonation_token() else {
            return false;
        };
        if matches!(
            token_granted(&token, &mut own, GENERIC_READ | DELETE),
            Ok(true)
        ) {
            return true;
        }
        if !matches!(token_granted(&token, &mut own, GENERIC_READ), Ok(true)) {
            return false;
        }
        match read_descriptor(parent, parts) {
            Ok(mut parent) => matches!(
                token_granted(&token, &mut parent, FILE_DELETE_CHILD),
                Ok(true)
            ),
            Err(_) => false,
        }
    }

    /// An impersonation duplicate of the process's own token, for AccessCheck.
    fn own_impersonation_token() -> io::Result<OwnedHandle> {
        use windows_sys::Win32::Security::{
            DuplicateToken, SecurityImpersonation, TOKEN_DUPLICATE, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut process_token = std::ptr::null_mut();
        // SAFETY: the pseudo handle needs no closing; `process_token` is an out pointer.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                &mut process_token,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let process_token = OwnedHandle(process_token);
        let mut impersonation = std::ptr::null_mut();
        // SAFETY: `process_token` is a live token opened with TOKEN_DUPLICATE.
        if unsafe { DuplicateToken(process_token.0, SecurityImpersonation, &mut impersonation) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle(impersonation))
    }

    /// The security of a folder a move is about to remove, only when a folder
    /// created again with exactly that descriptor would still let THIS user
    /// do everything a restore does with it ([`RECREATE_RIGHTS`]). `None` when
    /// it wouldn't, or when that can't be established (the descriptor can't
    /// be read, or AccessCheck itself fails): the folder is then not recorded
    /// at all and is recreated as before, inheriting from its parent. Without
    /// this, a folder whose list doesn't let its owner add children (a
    /// Cygwin `chmod 555` deny entry, an empty list) would be recreated
    /// exactly and the restore would then fail to put anything into it, where
    /// recreating it inheriting succeeded.
    pub(crate) fn capture_directory_security(file: &File) -> Option<ObjectSecurity> {
        let mut descriptor = read_descriptor(
            file,
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
        )
        .ok()?;
        directory_security_from_descriptor(&mut descriptor)
    }

    /// [`super::DirectoryMetadata::still_usable`]: the recorded owner, group
    /// and permission list as one descriptor, checked exactly as
    /// [`capture_directory_security`] checked the folder when it recorded it.
    /// Anything that can't be established (a part missing, a list Windows
    /// can't read, AccessCheck failing) counts as "no".
    pub(crate) fn recorded_security_usable(security: &ObjectSecurity) -> bool {
        let (Some(owner), Some(group), Some(dacl)) = (
            security.owner.as_deref(),
            security.group.as_deref(),
            security.dacl.as_deref(),
        ) else {
            return false;
        };
        match descriptor_cells(&format!("{owner}{group}{dacl}")) {
            Ok(mut cells) => restore_tokens_granted(&mut cells, RECREATE_RIGHTS),
            Err(_) => false,
        }
    }

    /// [`capture_directory_security`] for an already-read self-relative
    /// descriptor with owner, group and DACL.
    pub(super) fn directory_security_from_descriptor(
        descriptor: &mut [u64],
    ) -> Option<ObjectSecurity> {
        if !restore_tokens_granted(descriptor, RECREATE_RIGHTS) {
            return None;
        }
        // With no permission list to give back (a NULL list, or one that
        // couldn't be written as text) the folder would be recreated
        // inheriting, and what this user may do with THAT folder is not what
        // was just checked; record nothing, exactly as before.
        let security = security_from_descriptor(descriptor);
        security.dacl.is_some().then_some(security)
    }

    /// Tests: [`descriptor_cells`], so the decisions above can be checked for
    /// a list no folder this process could reopen would have.
    #[cfg(test)]
    pub(super) fn descriptor_cells_for_test(sddl: &str) -> io::Result<Vec<u64>> {
        descriptor_cells(sddl)
    }

    /// The self-relative descriptor `sddl` describes, in the aligned cells
    /// `read_descriptor` returns.
    fn descriptor_cells(sddl: &str) -> io::Result<Vec<u64>> {
        use windows_sys::Win32::Security::GetSecurityDescriptorLength;
        let descriptor = descriptor_from_sddl(sddl)?;
        // SAFETY: a valid self-relative descriptor from the SDDL conversion.
        let length = unsafe { GetSecurityDescriptorLength(descriptor.0) } as usize;
        let mut cells = vec![0_u64; length.div_ceil(8)];
        // SAFETY: `cells` holds at least `length` bytes; the source is live.
        unsafe {
            std::ptr::copy_nonoverlapping(
                descriptor.0.cast::<u8>(),
                cells.as_mut_ptr().cast::<u8>(),
                length,
            );
        }
        Ok(cells)
    }

    struct OwnedHandle(windows_sys::Win32::Foundation::HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the handle came from OpenProcessToken, DuplicateToken
                // or GetTokenInformation(TokenLinkedToken), and is closed once.
                unsafe {
                    windows_sys::Win32::Foundation::CloseHandle(self.0);
                }
            }
        }
    }

    /// Whether every token a later restore may run with is granted `desired`
    /// on the descriptor (see [`super::record_decision`]). Anything that
    /// can't be established counts as "no", so the folder is not recorded.
    fn restore_tokens_granted(descriptor: &mut [u64], desired: u32) -> bool {
        use windows_sys::Win32::Security::{
            DuplicateToken, SecurityImpersonation, TOKEN_DUPLICATE, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut process_token = std::ptr::null_mut();
        // SAFETY: the pseudo handle needs no closing; `process_token` is an out pointer.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                &mut process_token,
            )
        } == 0
        {
            return false;
        }
        let process_token = OwnedHandle(process_token);
        let own = {
            let mut impersonation = std::ptr::null_mut();
            // SAFETY: `process_token` is a live token opened with TOKEN_DUPLICATE.
            if unsafe { DuplicateToken(process_token.0, SecurityImpersonation, &mut impersonation) }
                == 0
            {
                Err(io::Error::last_os_error())
            } else {
                let impersonation = OwnedHandle(impersonation);
                token_granted(&impersonation, descriptor, desired)
            }
        };
        let linked = linked_token_check(&process_token, descriptor, desired);
        super::record_decision(own, linked)
    }

    /// For a process running elevated with a split token (UAC's "Run as
    /// administrator", TokenElevationTypeFull), the AccessCheck of its linked
    /// limited token: the token the same person's unelevated Code Hangar will
    /// restore with. Any other elevation type has no other token to check.
    fn linked_token_check(
        process_token: &OwnedHandle,
        descriptor: &mut [u64],
        desired: u32,
    ) -> super::LinkedTokenCheck {
        use windows_sys::Win32::Security::{
            GetTokenInformation, TokenElevationType, TokenElevationTypeFull, TokenLinkedToken,
            TOKEN_ELEVATION_TYPE, TOKEN_LINKED_TOKEN,
        };

        let mut elevation_type: TOKEN_ELEVATION_TYPE = 0;
        let mut returned = 0_u32;
        // SAFETY: `elevation_type` is a writable TOKEN_ELEVATION_TYPE of the stated size.
        if unsafe {
            GetTokenInformation(
                process_token.0,
                TokenElevationType,
                (&mut elevation_type as *mut TOKEN_ELEVATION_TYPE).cast(),
                std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
                &mut returned,
            )
        } == 0
        {
            return super::LinkedTokenCheck::Unavailable;
        }
        if elevation_type != TokenElevationTypeFull {
            return super::LinkedTokenCheck::NotElevated;
        }
        let mut linked = TOKEN_LINKED_TOKEN {
            LinkedToken: std::ptr::null_mut(),
        };
        // SAFETY: `linked` is a writable TOKEN_LINKED_TOKEN of the stated size;
        // the returned handle is owned (and closed) by OwnedHandle below.
        if unsafe {
            GetTokenInformation(
                process_token.0,
                TokenLinkedToken,
                (&mut linked as *mut TOKEN_LINKED_TOKEN).cast(),
                std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32,
                &mut returned,
            )
        } == 0
            || linked.LinkedToken.is_null()
        {
            return super::LinkedTokenCheck::Unavailable;
        }
        // Without SeTcbPrivilege this is an identification-level impersonation
        // token, which is what AccessCheck needs.
        let linked = OwnedHandle(linked.LinkedToken);
        super::LinkedTokenCheck::Linked(token_granted(&linked, descriptor, desired))
    }

    /// AccessCheck of an impersonation (or identification) token against a
    /// self-relative descriptor for `desired` file rights. Ok(true) only when
    /// every desired right is granted.
    fn token_granted(
        token: &OwnedHandle,
        descriptor: &mut [u64],
        desired: u32,
    ) -> io::Result<bool> {
        use windows_sys::Win32::Security::{AccessCheck, MapGenericMask, GENERIC_MAPPING};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        };

        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ,
            GenericWrite: FILE_GENERIC_WRITE,
            GenericExecute: FILE_GENERIC_EXECUTE,
            GenericAll: FILE_ALL_ACCESS,
        };
        let mut desired = desired;
        // SAFETY: both pointers are to live locals.
        unsafe { MapGenericMask(&mut desired, &mapping) };
        // Room for the privileges AccessCheck may report; too little room is
        // an error, and an error records nothing.
        let mut privileges = [0_u64; 32];
        let mut privileges_length = std::mem::size_of_val(&privileges) as u32;
        let mut granted = 0_u32;
        let mut status = 0;
        // SAFETY: `descriptor` is a live self-relative descriptor with owner,
        // group and DACL; every out pointer is to a live local of the stated size.
        if unsafe {
            AccessCheck(
                descriptor.as_mut_ptr().cast(),
                token.0,
                desired,
                &mapping,
                privileges.as_mut_ptr().cast(),
                &mut privileges_length,
                &mut granted,
                &mut status,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(status != 0 && granted & desired == desired)
    }

    pub(super) fn security_from_descriptor(descriptor: &mut [u64]) -> ObjectSecurity {
        // An owner or group fragment is a real record only with a SID after
        // its prefix. A permission list is a real record whenever it is
        // present and non-NULL, INCLUDING an empty one: an unprotected empty
        // list is exactly "D:", and dropping it by length would recreate the
        // object inheriting from its parent, open to whoever the parent lets
        // in. (A FOLDER with an empty list is still not recorded: it grants
        // its owner no right to add children, so `capture_directory_security`
        // leaves it out and it is recreated as before.)
        let fragment = |descriptor: &mut [u64], information, prefix: &str, allow_empty: bool| {
            sddl_fragment(descriptor, information).ok().filter(|text| {
                text.starts_with(prefix) && (allow_empty || text.len() > prefix.len())
            })
        };
        let dacl_present = {
            let mut present = 0;
            let mut dacl = std::ptr::null_mut();
            let mut defaulted = 0;
            // SAFETY: `descriptor` is the live self-relative descriptor read above.
            let ok = unsafe {
                GetSecurityDescriptorDacl(
                    descriptor.as_mut_ptr().cast(),
                    &mut present,
                    &mut dacl,
                    &mut defaulted,
                )
            };
            ok != 0 && present != 0 && !dacl.is_null()
        };
        ObjectSecurity {
            owner: fragment(descriptor, OWNER_SECURITY_INFORMATION, "O:", false),
            group: fragment(descriptor, GROUP_SECURITY_INFORMATION, "G:", false),
            dacl: if dacl_present {
                fragment(descriptor, DACL_SECURITY_INFORMATION, "D:", true)
            } else {
                None
            },
        }
    }

    fn is_owner_refusal(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(ERROR_INVALID_OWNER | ERROR_INVALID_PRIMARY_GROUP | ERROR_PRIVILEGE_NOT_HELD)
        )
    }

    /// Run `create` with the recorded descriptor. Owner and group are asked
    /// for first; when Windows refuses to let this user name that owner (a
    /// folder an elevated tool created belongs to Administrators), the object
    /// is created with the permission list alone and this user as its owner.
    /// The permission list is what decides who may open it, and it is the
    /// part that is checked afterwards. With no recorded list, `create` runs
    /// with no descriptor: exactly what happened before.
    pub(crate) fn with_create_security<T>(
        security: &ObjectSecurity,
        mut create: impl FnMut(*const SECURITY_ATTRIBUTES) -> io::Result<T>,
    ) -> io::Result<T> {
        let Some(dacl) = security.dacl.as_deref() else {
            return create(std::ptr::null());
        };
        let owner_group = format!(
            "{}{}",
            security.owner.as_deref().unwrap_or(""),
            security.group.as_deref().unwrap_or("")
        );
        if !owner_group.is_empty() {
            let descriptor = descriptor_from_sddl(&format!("{owner_group}{dacl}"))?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: 0,
            };
            match create(&attributes) {
                Err(error) if is_owner_refusal(&error) => {}
                other => return other,
            }
        }
        let descriptor = descriptor_from_sddl(dacl)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        create(&attributes)
    }

    /// Make the object's permission list and its protected flag exactly the
    /// recorded ones, and prove it. Windows may merge what the parent passes
    /// down into a list given at creation; the exact list is then written
    /// through the same handle (WRITE_DAC) and read back.
    pub(crate) fn ensure_dacl(file: &File, security: &ObjectSecurity) -> io::Result<()> {
        let Some(dacl) = security.dacl.as_deref() else {
            return Ok(());
        };
        if hangar_fs::windows_dacl_matches_sddl(file, dacl)? {
            return Ok(());
        }
        hangar_fs::apply_windows_dacl_sddl(file, dacl)?;
        if hangar_fs::windows_dacl_matches_sddl(file, dacl)? {
            Ok(())
        } else {
            Err(io::Error::other(
                "Windows did not keep the recorded permissions",
            ))
        }
    }

    pub(crate) fn read_attributes(file: &File) -> io::Result<u32> {
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: `basic` is a writable FILE_BASIC_INFO of the stated size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(basic.FileAttributes)
    }

    /// Give back the restorable attributes (see [`RESTORABLE_ATTRIBUTES`]),
    /// leaving every other attribute as it is, and prove it. Times are left
    /// unchanged (zero means "don't change" to FileBasicInfo).
    pub(crate) fn ensure_attributes(file: &File, recorded: u32) -> io::Result<()> {
        let wanted = recorded & RESTORABLE_ATTRIBUTES;
        let current = read_attributes(file)?;
        if current & RESTORABLE_ATTRIBUTES == wanted {
            return Ok(());
        }
        let mut next = (current & FILE_ATTRIBUTE_VALID_SET_FLAGS & !RESTORABLE_ATTRIBUTES) | wanted;
        next &= !FILE_ATTRIBUTE_NORMAL;
        if next == 0 {
            next = FILE_ATTRIBUTE_NORMAL;
        }
        let basic = FILE_BASIC_INFO {
            FileAttributes: next,
            ..FILE_BASIC_INFO::default()
        };
        // SAFETY: `basic` is a readable FILE_BASIC_INFO of the stated size.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FileBasicInfo,
                (&basic as *const FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_attributes(file)? & RESTORABLE_ATTRIBUTES == wanted {
            Ok(())
        } else {
            Err(io::Error::other(
                "Windows did not keep the recorded attributes",
            ))
        }
    }

    pub(crate) fn read_case_sensitive(file: &File) -> Option<bool> {
        let mut flags: u32 = 0;
        // SAFETY: `flags` is a writable 4-byte FILE_CASE_SENSITIVE_INFO.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FILE_CASE_SENSITIVE_INFO,
                (&mut flags as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        (ok != 0).then_some(flags & FILE_CS_FLAG_CASE_SENSITIVE_DIR != 0)
    }

    /// Set the folder's case-sensitivity flag to the recorded value, while it
    /// is still empty, and prove it. Nothing is called when it already is.
    pub(crate) fn ensure_case_sensitive(file: &File, recorded: bool) -> io::Result<()> {
        let current = read_case_sensitive(file);
        // Case-insensitive is what a folder is unless told otherwise; only a
        // folder that came out case-sensitive (its parent is) needs clearing.
        if current == Some(recorded) || (!recorded && current != Some(true)) {
            return Ok(());
        }
        let flags: u32 = if recorded {
            FILE_CS_FLAG_CASE_SENSITIVE_DIR
        } else {
            0
        };
        // SAFETY: `flags` is a readable 4-byte FILE_CASE_SENSITIVE_INFO.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FILE_CASE_SENSITIVE_INFO,
                (&flags as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_case_sensitive(file) == Some(recorded) {
            Ok(())
        } else {
            Err(io::Error::other(
                "Windows did not keep the recorded case-sensitivity setting",
            ))
        }
    }
}

#[cfg(windows)]
pub(crate) use platform::{
    capture_directory_security, capture_security, created_folder_removable, ensure_attributes,
    ensure_case_sensitive, ensure_dacl, read_attributes, read_case_sensitive, with_create_security,
};

#[cfg(not(windows))]
pub(crate) fn capture_security(_file: &File) -> ObjectSecurity {
    ObjectSecurity::default()
}

/// Off Windows there is no descriptor to record (and nothing to check it
/// against): the record holds no security, as before.
#[cfg(not(windows))]
pub(crate) fn capture_directory_security(_file: &File) -> Option<ObjectSecurity> {
    Some(ObjectSecurity::default())
}

#[cfg(not(windows))]
pub(crate) fn read_attributes(_file: &File) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows attributes exist only on Windows",
    ))
}

#[cfg(not(windows))]
pub(crate) fn read_case_sensitive(_file: &File) -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_round_trips_and_an_unknown_one_is_not_used() {
        let metadata = DirectoryMetadata {
            version: DIRECTORY_METADATA_VERSION,
            security: ObjectSecurity {
                owner: Some("O:S-1-5-21-1-2-3-1001".to_string()),
                group: Some("G:S-1-5-21-1-2-3-513".to_string()),
                dacl: Some("D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)".to_string()),
            },
            attributes: Some(0x12),
            case_sensitive: Some(true),
        };
        let json = metadata.to_json();
        assert_eq!(DirectoryMetadata::from_json(&json), Some(metadata.clone()));
        // Deterministic: the same folder always gives the same record.
        assert_eq!(json, metadata.to_json());
        assert!(!json.contains("time"));

        let other_version = json.replace("\"version\":1", "\"version\":2");
        assert_eq!(DirectoryMetadata::from_json(&other_version), None);
        assert_eq!(DirectoryMetadata::from_json("not json"), None);

        let recorded = RecordedDirectories::from_journal(vec![
            ("C:\\p\\a".to_string(), json.clone()),
            ("C:\\p\\b".to_string(), "{broken".to_string()),
            (
                "C:\\p\\c".to_string(),
                DirectoryMetadata {
                    version: DIRECTORY_METADATA_VERSION,
                    ..DirectoryMetadata::default()
                }
                .to_json(),
            ),
        ]);
        assert_eq!(recorded.get(Path::new("C:\\p\\a")), Some(&metadata));
        assert_eq!(recorded.get(Path::new("C:\\p\\b")), None);
        assert_eq!(
            recorded.get(Path::new("C:\\p\\c")),
            None,
            "nothing to give back"
        );
        assert_eq!(recorded.get(Path::new("C:\\p")), None);
        assert!(RecordedDirectories::none()
            .get(Path::new("C:\\p\\a"))
            .is_none());
    }

    /// An elevated Move whose AccessCheck passed only through Administrators
    /// recorded the folder, so the person's unelevated Restore recreated a
    /// folder it couldn't add to and failed where cdbf31b succeeded. Elevated,
    /// the linked limited token must pass too; when it can't be read, or its
    /// check errors, nothing is recorded (the folder comes back as before).
    #[test]
    fn an_elevated_move_records_a_folder_only_when_the_limited_token_could_restore_it() {
        let denied = || Err(io::Error::from_raw_os_error(5));
        // Not elevated: the process's own check decides, as before.
        assert!(record_decision(Ok(true), LinkedTokenCheck::NotElevated));
        assert!(!record_decision(Ok(false), LinkedTokenCheck::NotElevated));
        assert!(!record_decision(denied(), LinkedTokenCheck::NotElevated));
        // Elevated: both must pass.
        assert!(record_decision(
            Ok(true),
            LinkedTokenCheck::Linked(Ok(true))
        ));
        assert!(
            !record_decision(Ok(true), LinkedTokenCheck::Linked(Ok(false))),
            "only Administrators may add to it: not recorded"
        );
        assert!(!record_decision(
            Ok(true),
            LinkedTokenCheck::Linked(denied())
        ));
        assert!(!record_decision(
            Ok(false),
            LinkedTokenCheck::Linked(Ok(true))
        ));
        assert!(
            !record_decision(Ok(true), LinkedTokenCheck::Unavailable),
            "elevated without a readable linked token: not recorded"
        );
    }

    /// The lookup a restore makes: the latest removal of each folder above the
    /// file, from whichever move removed it, used only when it is `done`,
    /// recorded something, and is not older than the entry's own move.
    #[cfg(windows)]
    #[test]
    fn the_folder_records_come_from_the_latest_move_that_removed_each_folder() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        let record = |dacl: &str| {
            DirectoryMetadata {
                version: DIRECTORY_METADATA_VERSION,
                security: ObjectSecurity {
                    dacl: Some(dacl.to_string()),
                    ..ObjectSecurity::default()
                },
                ..DirectoryMetadata::default()
            }
            .to_json()
        };
        let empty = DirectoryMetadata {
            version: DIRECTORY_METADATA_VERSION,
            ..DirectoryMetadata::default()
        }
        .to_json();
        let insert = |operation: i64, path: &str, status: &str, json: Option<String>| {
            conn.execute(
                "INSERT INTO operation(id, kind, status, plan_json, created_at)
                 VALUES(?1, 'quarantine', 'done', '{}', 'now')
                 ON CONFLICT(id) DO NOTHING",
                [operation],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status, directory_metadata)
                 VALUES(?1, 'remove_dir', ?2, ?3, ?4)",
                rusqlite::params![operation, path, status, json],
            )
            .unwrap();
        };
        insert(1, "C:\\p\\a", "done", Some(record("D:P(A;;FA;;;S-1-5-1)")));
        insert(1, "C:\\p", "done", Some(record("D:P(A;;FA;;;S-1-5-2)")));
        // A later move removed C:\p\a again, as a different folder.
        insert(2, "C:\\p\\a", "done", Some(record("D:P(A;;FA;;;S-1-5-3)")));
        // The latest move removed C:\q unrecordable: the older record is stale.
        insert(4, "C:\\q", "done", Some(record("D:P(A;;FA;;;S-1-5-5)")));
        insert(5, "C:\\q", "done", Some(empty));
        // A later removal of C:\s that recorded nothing at all (a delete).
        insert(4, "C:\\s", "done", Some(record("D:P(A;;FA;;;S-1-5-6)")));
        insert(5, "C:\\s", "done", None);

        let recorded =
            RecordedDirectories::load_for(&conn, Path::new("C:\\p\\a\\file.bin"), 1).unwrap();
        let dacl = |path: &str| {
            recorded
                .get(Path::new(path))
                .and_then(|metadata| metadata.security.dacl.clone())
        };
        assert_eq!(dacl("C:\\p\\a").as_deref(), Some("D:P(A;;FA;;;S-1-5-3)"));
        assert_eq!(dacl("C:\\p").as_deref(), Some("D:P(A;;FA;;;S-1-5-2)"));
        let q = RecordedDirectories::load_for(&conn, Path::new("C:\\q\\file.bin"), 1).unwrap();
        assert!(q.is_empty(), "the latest record of C:\\q is empty");
        let s = RecordedDirectories::load_for(&conn, Path::new("C:\\s\\file.bin"), 1).unwrap();
        assert!(s.is_empty(), "the latest removal of C:\\s recorded nothing");
        assert!(
            RecordedDirectories::load_for(&conn, Path::new("C:\\r\\file.bin"), 1)
                .unwrap()
                .is_empty()
        );

        // (e) An entry moved by operation 2 lived in the C:\p that existed
        // when operation 2 ran; operation 1's removal of C:\p removed an
        // earlier folder, so its record is not used. Operation 2's own record
        // of C:\p\a is.
        let newer =
            RecordedDirectories::load_for(&conn, Path::new("C:\\p\\a\\file.bin"), 2).unwrap();
        assert_eq!(
            newer
                .get(Path::new("C:\\p\\a"))
                .and_then(|metadata| metadata.security.dacl.as_deref()),
            Some("D:P(A;;FA;;;S-1-5-3)")
        );
        assert!(
            newer.get(Path::new("C:\\p")).is_none(),
            "a record older than the entry's own move"
        );

        // (d) A newer removal that never completed (`pending`), or failed,
        // means C:\p existed again after the recorded removal: neither it nor
        // the older record is used.
        for (operation, status) in [(3, "pending"), (6, "failed")] {
            insert(
                operation,
                "C:\\p",
                status,
                Some(record("D:P(A;;FA;;;S-1-5-4)")),
            );
            let after =
                RecordedDirectories::load_for(&conn, Path::new("C:\\p\\a\\file.bin"), 1).unwrap();
            assert!(after.get(Path::new("C:\\p")).is_none(), "{status}");
            assert!(after.get(Path::new("C:\\p\\a")).is_some(), "{status}");
        }

        // One indexed point read per level, not a scan of every item.
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT from_path, operation_id, status, directory_metadata FROM operation_item
                 WHERE action = 'remove_dir' AND from_path = ?1
                 ORDER BY id DESC LIMIT 1",
            )
            .unwrap()
            .query_map(["C:\\p"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_opitem_remove_dir_path")),
            "{plan:?}"
        );
    }

    /// A handle with READ_CONTROL (and WRITE_DAC when asked), which the owner
    /// always gets, plus FILE_READ_ATTRIBUTES when the folder's list allows
    /// it (an empty list doesn't).
    ///
    /// CreateFileW directly: std's open also asks for SYNCHRONIZE, which an
    /// empty list doesn't grant even to the owner.
    #[cfg(windows)]
    fn try_open_directory(path: &Path, write_dac: bool) -> io::Result<File> {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let base = READ_CONTROL | if write_dac { WRITE_DAC } else { 0 };
        let open = |access: u32| {
            // SAFETY: `wide` is NUL terminated; the handle is owned by the File.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                Err(io::Error::last_os_error())
            } else {
                // SAFETY: a fresh handle owned by nothing else.
                Ok(unsafe { File::from_raw_handle(handle as _) })
            }
        };
        open(base | FILE_READ_ATTRIBUTES).or_else(|_| open(base))
    }

    #[cfg(windows)]
    fn open_directory(path: &Path, write_dac: bool) -> File {
        try_open_directory(path, write_dac).unwrap()
    }

    /// Give `path` exactly `sddl` (no inheritance propagation), run `check`,
    /// then give it back a list its owner can remove, so the temp folder can
    /// be cleaned up even when `check` panics.
    #[cfg(windows)]
    fn with_dacl(path: &Path, sddl: &str, check: impl FnOnce(&File)) {
        struct Reset<'a>(&'a Path);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                // The owner keeps WRITE_DAC whatever the list says. Never
                // panic here: this may run while a failed check unwinds.
                if let Ok(handle) = try_open_directory(self.0, true) {
                    let _ = hangar_fs::apply_windows_dacl_sddl(&handle, "D:(A;OICI;FA;;;WD)");
                }
            }
        }
        let _reset = Reset(path);
        hangar_fs::apply_windows_dacl_sddl(&open_directory(path, true), sddl).unwrap();
        check(&open_directory(path, false));
    }

    #[cfg(windows)]
    fn owner_sid(path: &Path) -> String {
        capture_security(&open_directory(path, false))
            .owner
            .unwrap()
            .trim_start_matches("O:")
            .to_string()
    }

    /// M3: an unprotected EMPTY permission list is exactly "D:". A length
    /// check dropped it, so the folder came back inheriting, open to whoever
    /// its parent lets in. It is now a real list...
    ///
    /// M2: ...but a folder with it is still NOT recorded, and neither is one
    /// whose list denies its owner adding children (a Cygwin `chmod 555`
    /// deny entry): recreating either exactly would make the restore fail to
    /// put anything back into it, where recreating it inheriting succeeds. A
    /// folder the owner may fully use is recorded.
    #[cfg(windows)]
    #[test]
    fn only_folders_a_restore_could_fill_again_are_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let owner = owner_sid(&folder);

        // Checked on the descriptor itself: a folder with an empty list can't
        // be opened again by a process whose token is restricted (as a
        // sandboxed test runner's is), owner or not.
        let cells = |dacl: &str| {
            platform::descriptor_cells_for_test(&format!("O:{owner}G:{owner}{dacl}")).unwrap()
        };
        let usable = format!("D:P(A;OICI;FA;;;{owner})");
        assert_eq!(
            platform::directory_security_from_descriptor(&mut cells(&usable))
                .and_then(|security| security.dacl),
            Some(usable.clone()),
            "a folder its owner may fully use is recorded"
        );
        for empty in ["D:", "D:P"] {
            // M3: an empty list is a real list, "D:" included (a length
            // check used to drop exactly "D:")...
            assert_eq!(
                platform::security_from_descriptor(&mut cells(empty))
                    .dacl
                    .as_deref(),
                Some(empty)
            );
            // ...M2: but a folder with one is not recorded: it lets no one,
            // its owner included, add anything to it.
            assert_eq!(
                platform::directory_security_from_descriptor(&mut cells(empty)),
                None,
                "{empty}"
            );
        }

        // The same check, made again on a RECORD before a restore applies
        // it: a record that would not let this user fill the folder now,
        // one Windows can't read, or one missing its owner, is not used.
        let record = |owner_part: Option<String>, dacl: &str| DirectoryMetadata {
            version: DIRECTORY_METADATA_VERSION,
            security: ObjectSecurity {
                group: owner_part.as_ref().map(|o| o.replacen("O:", "G:", 1)),
                owner: owner_part,
                dacl: Some(dacl.to_string()),
            },
            ..DirectoryMetadata::default()
        };
        let o = Some(format!("O:{owner}"));
        assert!(record(o.clone(), &usable).still_usable());
        assert!(!record(
            o.clone(),
            &format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})")
        )
        .still_usable());
        // Everything needed to fill it, but not DELETE: a folder made from
        // it couldn't be removed again by this user after a failed restore.
        let no_delete = format!("D:P(A;;0x1601af;;;{owner})");
        assert!(!record(o.clone(), &no_delete).still_usable());
        assert_eq!(
            platform::directory_security_from_descriptor(&mut cells(&no_delete)),
            None,
            "not recorded without DELETE"
        );
        assert!(record(o.clone(), &format!("D:P(A;;0x1701af;;;{owner})")).still_usable());
        assert!(!record(o.clone(), "D:P").still_usable());
        assert!(!record(o, "D:(A;;ZZ;;;nobody)").still_usable());
        assert!(
            !record(None, &usable).still_usable(),
            "no owner to check with"
        );

        // Deny add-file and add-subfolder (0x6) to the owner, allow the rest.
        with_dacl(
            &folder,
            &format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})"),
            |handle| assert!(DirectoryMetadata::capture(handle).is_empty()),
        );
        // No FILE_WRITE_ATTRIBUTES (read, list, add, traverse only).
        with_dacl(
            &folder,
            &format!("D:P(A;OICI;0x1200af;;;{owner})"),
            |handle| assert!(DirectoryMetadata::capture(handle).is_empty()),
        );
        let usable = format!("D:P(A;OICI;FA;;;{owner})");
        with_dacl(&folder, &usable, |handle| {
            let metadata = DirectoryMetadata::capture(handle);
            assert!(!metadata.is_empty());
            assert_eq!(metadata.security.dacl.as_deref(), Some(usable.as_str()));
        });
    }
}
