//! Private Windows storage boundary for Code Hangar-owned state.
//!
//! The ordinary path validator proves locality and pins the directory identity.
//! This layer additionally removes inherited access for unrelated local
//! principals before any application bytes are created or read. Existing
//! descendants are migrated through no-follow, no-recall handles.

use std::path::Path;

#[cfg(windows)]
use std::fs;

use crate::PinnedLocalDirectory;

/// Prepare the desktop app-data root and migrate every existing app-owned
/// descendant to the private DACL.
pub fn prepare_private_app_storage(path: &Path) -> Result<PinnedLocalDirectory, String> {
    prepare_private_storage_directory(path)
}

/// Protect and pin only this directory. This is the secondary-process route:
/// it secures the app-data traversal boundary without reopening SQLite, WAL,
/// key or recovery descendants held by the primary desktop process.
pub fn prepare_private_storage_root(path: &Path) -> Result<PinnedLocalDirectory, String> {
    // Every process that opens Code Hangar's data comes through here (the desktop app, the
    // connector and the command-line tool): make what it creates belong to the user even
    // when it runs as administrator. Best effort; the checks below still decide.
    let _ = hangar_fs::own_new_objects_as_current_user();
    let guard = crate::prepare_local_storage_directory(path)?;
    #[cfg(windows)]
    {
        guard.verify()?;
        let root = PrivateObject::open(path, true)?;
        if root.volume_id != guard.volume_id || root.inode_key != guard.inode_key {
            return Err(private_storage_error());
        }
        root.make_private()?;
        root.verify_private()?;
        guard.verify()?;
    }
    Ok(guard)
}

/// Prepare one Code Hangar-owned storage directory and make its complete
/// existing tree private. The parent must already exist.
pub fn prepare_private_storage_directory(path: &Path) -> Result<PinnedLocalDirectory, String> {
    let guard = prepare_private_storage_root(path)?;
    #[cfg(windows)]
    {
        let root = PrivateObject::open(path, true)?;
        harden_children(path)?;
        root.verify_private()?;
        guard.verify()?;
    }
    Ok(guard)
}

#[cfg(windows)]
fn private_storage_error() -> String {
    "Code Hangar could not make its local data private for this Windows user. No application data was opened or saved."
        .to_string()
}

#[cfg(windows)]
struct PrivateObject {
    file: fs::File,
    volume_id: String,
    inode_key: String,
    directory: bool,
}

#[cfg(windows)]
impl PrivateObject {
    fn open(path: &Path, directory: bool) -> Result<Self, String> {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
        const FILE_TRAVERSE: u32 = 0x0000_0020;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

        let mut access = READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
        if directory {
            access |= FILE_LIST_DIRECTORY | FILE_TRAVERSE;
        }
        let mut options = fs::OpenOptions::new();
        options
            .access_mode(access)
            // Share ordinary data access, but keep the exact object from being
            // renamed, deleted or replaced until its DACL and children are done.
            .share_mode(FILE_SHARE_READ_WRITE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            );
        let file = options.open(path).map_err(|_| private_storage_error())?;
        let facts = object_facts(&file)?;
        if facts.directory != directory
            || facts.reparse_or_cloud
            || (!directory && facts.links != 1)
        {
            return Err(private_storage_error());
        }
        Ok(Self {
            file,
            volume_id: facts.volume_id,
            inode_key: facts.inode_key,
            directory,
        })
    }

    fn make_private(&self) -> Result<(), String> {
        hangar_fs::apply_current_user_private_dacl(&self.file, self.directory)
            .map_err(|_| private_storage_error())?;
        self.verify_private()
    }

    fn verify_private(&self) -> Result<(), String> {
        let facts = object_facts(&self.file)?;
        if facts.volume_id != self.volume_id
            || facts.inode_key != self.inode_key
            || facts.directory != self.directory
            || facts.reparse_or_cloud
            || (!self.directory && facts.links != 1)
            || !hangar_fs::windows_dacl_is_current_user_private(&self.file, self.directory)
                .map_err(|_| private_storage_error())?
        {
            return Err(private_storage_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
struct ObjectFacts {
    volume_id: String,
    inode_key: String,
    directory: bool,
    reparse_or_cloud: bool,
    links: u32,
}

#[cfg(windows)]
fn object_facts(file: &fs::File) -> Result<ObjectFacts, String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns a valid handle and info is a writable fixed-size output.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(private_storage_error());
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let blocked = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    Ok(ObjectFacts {
        volume_id: info.dwVolumeSerialNumber.to_string(),
        inode_key: index.to_string(),
        directory: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        reparse_or_cloud: info.dwFileAttributes & blocked != 0,
        links: info.nNumberOfLinks,
    })
}

#[cfg(windows)]
fn harden_children(directory: &Path) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|_| private_storage_error())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| private_storage_error())?;
    for entry in entries {
        let kind = entry.file_type().map_err(|_| private_storage_error())?;
        if kind.is_symlink() || (!kind.is_dir() && !kind.is_file()) {
            return Err(private_storage_error());
        }
        let path = entry.path();
        let object = PrivateObject::open(&path, kind.is_dir())?;
        object.make_private()?;
        if kind.is_dir() {
            // The no-delete-share object handle remains alive across the whole
            // recursive walk, so its path cannot be exchanged underneath us.
            harden_children(&path)?;
            object.verify_private()?;
        }
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        SetKernelObjectSecurity, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    };

    fn open_for_dacl(path: &Path, directory: bool) -> fs::File {
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let mut options = fs::OpenOptions::new();
        options
            .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
            .share_mode(0)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT
                    | if directory {
                        FILE_FLAG_BACKUP_SEMANTICS
                    } else {
                        0
                    },
            );
        options.open(path).unwrap()
    }

    fn make_world_readable(path: &Path, directory: bool) {
        let flags = if directory { "OICI" } else { "" };
        // Owner Rights retains the owner's ability to repair the deliberately
        // broad test DACL; Everyone is the exposure the migration must remove.
        let sddl = format!("D:P(A;{flags};FA;;;OW)(A;{flags};FR;;;WD)");
        let wide: Vec<u16> = std::ffi::OsStr::new(&sddl)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut descriptor = std::ptr::null_mut();
        assert_ne!(
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let file = open_for_dacl(path, directory);
        assert_ne!(
            unsafe {
                SetKernelObjectSecurity(
                    file.as_raw_handle() as _,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    descriptor,
                )
            },
            0
        );
        unsafe {
            LocalFree(descriptor);
        }
        assert!(!hangar_fs::windows_dacl_is_current_user_private(&file, directory).unwrap());
    }

    #[test]
    fn migrates_a_broad_existing_tree_to_the_private_dacl() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("app-data");
        let nested = root.join("edit-snapshots").join("one");
        fs::create_dir_all(&nested).unwrap();
        let payload = nested.join("secret.md");
        fs::write(&payload, b"private pre-image").unwrap();

        for (path, directory) in [
            (&root, true),
            (&root.join("edit-snapshots"), true),
            (&nested, true),
            (&payload, false),
        ] {
            make_world_readable(path, directory);
        }

        let guard = prepare_private_app_storage(&root).unwrap();
        guard.verify().unwrap();
        assert_eq!(fs::read(&payload).unwrap(), b"private pre-image");
        for (path, directory) in [
            (&root, true),
            (&root.join("edit-snapshots"), true),
            (&nested, true),
            (&payload, false),
        ] {
            let file = open_for_dacl(path, directory);
            assert!(
                hangar_fs::windows_dacl_is_current_user_private(&file, directory).unwrap(),
                "{} did not receive the private DACL",
                path.display()
            );
        }
    }

    #[test]
    fn refuses_a_hardlinked_existing_file_without_changing_its_bytes() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("app-data");
        fs::create_dir(&root).unwrap();
        let payload = root.join("payload");
        let peer = root.join("peer");
        fs::File::create(&payload)
            .unwrap()
            .write_all(b"must survive")
            .unwrap();
        fs::hard_link(&payload, &peer).unwrap();

        assert!(prepare_private_app_storage(&root).is_err());
        assert_eq!(fs::read(&payload).unwrap(), b"must survive");
        assert_eq!(fs::read(&peer).unwrap(), b"must survive");
    }

    #[test]
    fn secondary_route_does_not_open_a_locked_catalog_child() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("app-data");
        fs::create_dir(&root).unwrap();
        let catalog = root.join("codehangar.sqlite3");
        fs::write(&catalog, b"open catalog").unwrap();
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let mut options = fs::OpenOptions::new();
        options
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let locked_catalog = options.open(&catalog).unwrap();

        let root_guard = prepare_private_storage_root(&root).unwrap();
        let inbox = prepare_private_storage_directory(&root.join("shell-open-inbox")).unwrap();
        root_guard.verify().unwrap();
        inbox.verify().unwrap();
        PrivateObject::open(&root, true)
            .unwrap()
            .verify_private()
            .unwrap();
        PrivateObject::open(&root.join("shell-open-inbox"), true)
            .unwrap()
            .verify_private()
            .unwrap();
        assert_eq!(locked_catalog.metadata().unwrap().len(), 12);
    }
}
