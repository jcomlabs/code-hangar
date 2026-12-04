//! Data-only, length-delimited packs. The compiled catalog authorizes every byte.
use crate::Calibration;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 9] = b"CHMODEL1\n";
const MANIFEST_LIMIT: u32 = 32 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelPackManifest {
    pub schema: String,
    pub profile: String,
    pub model_id: String,
    pub revision: String,
    pub platform: String,
    pub runtime_api: u32,
    pub max_tokens: usize,
    pub files: Vec<PackFile>,
    pub calibration: Calibration,
    pub measured_ram_bytes: Option<u64>,
    pub measured_p95_ms: Option<u64>,
}

pub fn catalog() -> Vec<ModelPackManifest> {
    serde_json::from_str(include_str!("../resources/catalog.json")).expect("compiled catalog")
}

fn absolute_local(path: &Path) -> Result<PathBuf, String> {
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("Model resource paths cannot contain parent traversal.".into());
    }
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir().map_err(message)?.join(path))
    }
}

/// Hold every existing directory from the drive root down. On Windows these
/// handles exclude delete sharing, so an ancestor cannot become a junction
/// between local verification and the import's file operations.
fn pin_directory_chain(path: &Path) -> Result<Vec<File>, String> {
    let absolute = absolute_local(path)?;
    let mut paths = absolute
        .ancestors()
        .filter(|part| part.is_absolute())
        .collect::<Vec<_>>();
    paths.reverse();
    paths
        .into_iter()
        .map(|part| hangar_fs::open_local_directory_pinned_no_recall(part).map_err(message))
        .collect()
}

fn sha256_on_handle(file: &mut File) -> Result<String, String> {
    file.seek(SeekFrom::Start(0)).map_err(message)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(message)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(windows)]
fn verify_plain_single_link(file: &File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(message(std::io::Error::last_os_error()));
    }
    if info.nNumberOfLinks != 1
        || info.dwFileAttributes
            & (FILE_ATTRIBUTE_DIRECTORY
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
    {
        return Err("Model resource is linked, a folder or cloud-only.".into());
    }
    Ok(())
}

#[cfg(unix)]
fn verify_plain_single_link(file: &File) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(message)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err("Model resource is linked or not a file.".into());
    }
    Ok(())
}

#[cfg(not(any(windows, unix)))]
fn verify_plain_single_link(file: &File) -> Result<(), String> {
    if file.metadata().map_err(message)?.is_file() {
        Ok(())
    } else {
        Err("Model resource is not a file.".into())
    }
}

fn open_verified_resource(path: &Path) -> Result<File, String> {
    let file = hangar_fs::open_local_file_pinned_no_recall(path).map_err(message)?;
    verify_plain_single_link(&file)?;
    Ok(file)
}

#[cfg(windows)]
fn handle_identity(file: &File) -> Result<(u64, u64), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(message(std::io::Error::last_os_error()));
    }
    Ok((
        info.dwVolumeSerialNumber as u64,
        ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
    ))
}

fn open_new_output(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        options
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    }
    let file = options.open(path).map_err(message)?;
    verify_plain_single_link(&file)?;
    Ok(file)
}

#[cfg(windows)]
struct StagingDirectory {
    file: File,
    volume: u32,
    file_id: u64,
}

#[cfg(windows)]
fn open_staging_directory(path: &Path) -> Result<StagingDirectory, String> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, OPEN_EXISTING,
        },
    };
    const DELETE: u32 = 0x0001_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe extern "system" {
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *const std::ffi::c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: HANDLE,
        ) -> HANDLE;
    }
    let expected = hangar_fs::inspect_path_identity(path);
    let volume = expected
        .volume_id
        .as_deref()
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or("Staging directory identity unavailable.")?;
    let file_id = expected
        .inode_key
        .as_deref()
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Staging directory identity unavailable.")?;
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let raw = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_TRAVERSE | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(message(std::io::Error::last_os_error()));
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(raw, &mut info) } == 0 {
        let error = std::io::Error::last_os_error();
        unsafe { CloseHandle(raw) };
        return Err(message(error));
    }
    let opened_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if volume != info.dwVolumeSerialNumber
        || file_id != opened_id
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0
    {
        unsafe { CloseHandle(raw) };
        return Err("Staging directory changed or is redirected.".into());
    }
    Ok(StagingDirectory {
        file: unsafe { File::from_raw_handle(raw as _) },
        volume,
        file_id,
    })
}

#[cfg(windows)]
fn rename_staging_exact(
    staging: &StagingDirectory,
    pinned_root: &File,
    name: &str,
) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{Foundation::HANDLE, Storage::FileSystem::FILE_RENAME_INFO};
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
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Model destination must be one folder name",
        ));
    }
    let name = name.encode_utf16().collect::<Vec<_>>();
    let header = std::mem::size_of::<FILE_RENAME_INFO>();
    let total = header + name.len() * 2;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = pinned_root.as_raw_handle() as _;
        (*info).FileNameLength = (name.len() * 2) as u32;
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
            staging.file.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            total as u32,
            FILE_RENAME_INFORMATION,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(std::io::Error::from_raw_os_error(code as i32));
    }
    Ok(())
}

#[cfg(test)]
type OutputCreateHook = Box<dyn FnOnce(&Path)>;
#[cfg(test)]
type StagingHook = Box<dyn FnOnce(&Path, &Path, &Path)>;

#[cfg(test)]
thread_local! {
    static BEFORE_OUTPUT_CREATE: std::cell::RefCell<Option<OutputCreateHook>> =
        std::cell::RefCell::new(None);
    static AFTER_STAGING_VERIFIED: std::cell::RefCell<Option<StagingHook>> =
        std::cell::RefCell::new(None);
    static AFTER_OUTPUTS_CLOSED: std::cell::RefCell<Option<StagingHook>> =
        std::cell::RefCell::new(None);
    static BEFORE_PROMOTION: std::cell::RefCell<Option<StagingHook>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_before_output_create(path: &Path) {
    BEFORE_OUTPUT_CREATE.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(test)]
fn run_after_staging_verified(staging: &Path, output: &Path, destination: &Path) {
    AFTER_STAGING_VERIFIED.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(staging, output, destination);
        }
    });
}

#[cfg(test)]
fn run_after_outputs_closed(staging: &Path, output: &Path, destination: &Path) {
    AFTER_OUTPUTS_CLOSED.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(staging, output, destination);
        }
    });
}

#[cfg(test)]
fn run_before_promotion(staging: &Path, output: &Path, destination: &Path) {
    BEFORE_PROMOTION.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(staging, output, destination);
        }
    });
}

pub fn digest_file(path: &Path) -> Result<String, String> {
    let parent = path.parent().ok_or("Model resource has no parent.")?;
    let _pins = pin_directory_chain(parent)?;
    let mut source = hangar_fs::open_local_file_pinned_no_recall(path).map_err(message)?;
    if !source.metadata().map_err(message)?.is_file() {
        return Err("Model resource is not a file.".into());
    }
    sha256_on_handle(&mut source)
}
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Reject redirects in all existing components, including Windows junctions.
pub fn plain_path(path: &Path) -> Result<(), String> {
    for component in path.ancestors() {
        match fs::symlink_metadata(component) {
            Ok(meta) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    // Reparse, offline and recall attributes: never hydrate a
                    // cloud placeholder while importing or verifying resources.
                    if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
                        return Err(
                            "Reparse or cloud-only paths are not accepted for model resources."
                                .into(),
                        );
                    }
                }
                if meta.file_type().is_symlink() {
                    return Err("Linked model resources are not accepted.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(message(e)),
        }
    }
    Ok(())
}

pub fn installed_path(root: &Path, manifest: &ModelPackManifest) -> PathBuf {
    let pack_revision = blake3::hash(&serde_json::to_vec(manifest).expect("catalog manifest"));
    root.join(format!(
        "{}-{}-{}",
        manifest.profile.to_ascii_lowercase(),
        manifest.revision,
        &pack_revision.to_hex()[..16]
    ))
}
pub fn verify_directory(root: &Path, manifest: &ModelPackManifest) -> Result<(), String> {
    if !catalog().contains(manifest) {
        return Err("This model revision is not authorized.".into());
    }
    verify_files(root, manifest)
}
fn verify_files(root: &Path, manifest: &ModelPackManifest) -> Result<(), String> {
    let _pins = pin_directory_chain(root)?;
    plain_path(root)?;
    for item in &manifest.files {
        let path = root.join(&item.name);
        plain_path(&path)?;
        let mut file = open_verified_resource(&path)?;
        if file.metadata().map_err(message)?.len() != item.bytes
            || sha256_on_handle(&mut file)? != item.sha256
        {
            return Err(format!("Model resource failed verification: {}", item.name));
        }
    }
    Ok(())
}

/// After the directory rename, bind every visible leaf back to the writer
/// handle that was hashed in staging. Keep the verified leaves open until the
/// import returns so a concurrent replacement cannot follow this check.
#[cfg(windows)]
fn verify_promoted_exact(
    destination: &Path,
    manifest: &ModelPackManifest,
    expected: &[(u64, u64)],
) -> Result<Vec<File>, String> {
    if expected.len() != manifest.files.len() {
        return Err("Model resource identity list is incomplete.".into());
    }
    let mut held = Vec::with_capacity(expected.len());
    for (item, identity) in manifest.files.iter().zip(expected) {
        let mut file = open_verified_resource(&destination.join(&item.name))?;
        if handle_identity(&file)? != *identity
            || file.metadata().map_err(message)?.len() != item.bytes
            || sha256_on_handle(&mut file)? != item.sha256
        {
            return Err(format!(
                "Promoted model resource changed identity or content: {}",
                item.name
            ));
        }
        held.push(file);
    }
    Ok(held)
}
pub fn import_pack(source: &Path, root: &Path) -> Result<ModelPackManifest, String> {
    import_authorized(source, root, &catalog())
}
fn import_authorized(
    source: &Path,
    root: &Path,
    authorized: &[ModelPackManifest],
) -> Result<ModelPackManifest, String> {
    let source_path = absolute_local(source)?;
    let root = absolute_local(root)?;
    let source_parent = source_path.parent().ok_or("Model pack has no parent.")?;
    let _source_pins = pin_directory_chain(source_parent)?;
    plain_path(&source_path)?;
    let mut source = hangar_fs::open_local_file_pinned_no_recall(&source_path).map_err(message)?;
    let mut magic = [0; 9];
    source.read_exact(&mut magic).map_err(message)?;
    if &magic != MAGIC {
        return Err("Not a Code Hangar model pack.".into());
    }
    let mut length = [0; 4];
    source.read_exact(&mut length).map_err(message)?;
    let length = u32::from_le_bytes(length);
    if length == 0 || length > MANIFEST_LIMIT {
        return Err("Invalid manifest size.".into());
    }
    let mut bytes = vec![0; length as usize];
    source.read_exact(&mut bytes).map_err(message)?;
    let manifest: ModelPackManifest = serde_json::from_slice(&bytes).map_err(message)?;
    if !authorized.contains(&manifest) {
        return Err("Unknown, modified or incompatible model pack.".into());
    }
    // Defense in depth even if a catalog author makes a mistake.
    if manifest.files.len() > 8
        || manifest.files.iter().any(|f| {
            ![
                "model.onnx",
                "tokenizer.json",
                "config.json",
                "LICENSE",
                "evaluation.json",
            ]
            .contains(&f.name.as_str())
                || f.bytes > 700_000_000
        })
    {
        return Err("Invalid model resource catalog.".into());
    }
    let expected = 13 + u64::from(length) + manifest.files.iter().map(|f| f.bytes).sum::<u64>();
    if source.metadata().map_err(message)?.len() != expected {
        return Err("Pack size does not match its manifest.".into());
    }
    let root_parent = root.parent().ok_or("Model store has no parent.")?;
    let _root_parent_pins = pin_directory_chain(root_parent)?;
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(message(error)),
    }
    let _root_pins = pin_directory_chain(&root)?;
    #[cfg(windows)]
    let pinned_root = _root_pins.last().ok_or("Model store is not local.")?;
    let staging = tempfile::Builder::new()
        .prefix(".import-")
        .tempdir_in(&root)
        .map_err(message)?;
    #[cfg(windows)]
    let staged = open_staging_directory(staging.path())
        .map_err(|error| format!("Couldn't pin staging directory: {error}"))?;
    let mut outputs = Vec::with_capacity(manifest.files.len());
    #[cfg(windows)]
    let mut output_identities = Vec::with_capacity(manifest.files.len());
    for item in &manifest.files {
        let output_path = staging.path().join(&item.name);
        #[cfg(test)]
        run_before_output_create(&output_path);
        let mut output = open_new_output(&output_path)
            .map_err(|error| format!("Couldn't create staged output: {error}"))?;
        let copied =
            std::io::copy(&mut (&mut source).take(item.bytes), &mut output).map_err(message)?;
        if copied != item.bytes {
            return Err("Truncated model resource.".into());
        }
        output.sync_all().map_err(message)?;
        if output.metadata().map_err(message)?.len() != item.bytes
            || sha256_on_handle(&mut output)? != item.sha256
        {
            return Err(format!("Model resource failed verification: {}", item.name));
        }
        verify_plain_single_link(&output)?;
        #[cfg(windows)]
        output_identities.push(handle_identity(&output)?);
        outputs.push(output);
    }
    let destination = installed_path(&root, &manifest);
    if destination.parent() != Some(root.as_path()) {
        return Err("Invalid model resource catalog destination.".into());
    }
    #[cfg(windows)]
    let name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("Invalid model resource destination name.")?;
    #[cfg(test)]
    let sample_output = manifest
        .files
        .first()
        .map(|item| staging.path().join(&item.name))
        .unwrap_or_else(|| staging.path().to_path_buf());
    #[cfg(test)]
    run_after_staging_verified(staging.path(), &sample_output, &destination);
    #[cfg(windows)]
    {
        drop(outputs);
        #[cfg(test)]
        run_after_outputs_closed(staging.path(), &sample_output, &destination);
        // The directory handle pins the staged folder while these leaves are
        // reopened. Closing the writer handles is necessary for Windows to
        // rename a directory, so verify their exact identities on both sides
        // of that short rename window.
        let preverified = verify_promoted_exact(staging.path(), &manifest, &output_identities)?;
        drop(preverified);
        #[cfg(test)]
        run_before_promotion(staging.path(), &sample_output, &destination);
        let result = rename_staging_exact(&staged, pinned_root, name);
        if let Err(error) = result {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                verify_files(&destination, &manifest)?;
                return Ok(manifest);
            }
            return Err(format!("Couldn't promote staging directory: {error}"));
        }
        let promoted = hangar_fs::inspect_path_identity(&destination);
        if promoted.volume_id.as_deref() != Some(&staged.volume.to_string())
            || promoted.inode_key.as_deref() != Some(&staged.file_id.to_string())
        {
            return Err("Promoted model directory changed identity.".into());
        }
        let _verified = verify_promoted_exact(&destination, &manifest, &output_identities)?;
        Ok(manifest)
    }
    #[cfg(not(windows))]
    {
        drop(outputs);
        if destination.exists() {
            verify_files(&destination, &manifest)?;
            return Ok(manifest);
        }
        fs::rename(staging.path(), &destination).map_err(message)?;
        Ok(manifest)
    }
}

/// Build-time tooling only: packages already present, verified local resources.
pub fn write_pack(
    directory: &Path,
    destination: &Path,
    manifest: &ModelPackManifest,
) -> Result<(), String> {
    verify_directory(directory, manifest)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(message)?;
    let json = serde_json::to_vec(manifest).map_err(message)?;
    output.write_all(MAGIC).map_err(message)?;
    output
        .write_all(&(json.len() as u32).to_le_bytes())
        .map_err(message)?;
    output.write_all(&json).map_err(message)?;
    for item in &manifest.files {
        std::io::copy(
            &mut File::open(directory.join(&item.name)).map_err(message)?,
            &mut output,
        )
        .map_err(message)?;
    }
    output.sync_all().map_err(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn small_pack(temp: &tempfile::TempDir) -> (ModelPackManifest, PathBuf, PathBuf) {
        let mut manifest = catalog().remove(0);
        manifest.files = vec![PackFile {
            name: "model.onnx".into(),
            bytes: 3,
            sha256: format!("{:x}", Sha256::digest(b"abc")),
        }];
        let json = serde_json::to_vec(&manifest).unwrap();
        let mut bytes = MAGIC.to_vec();
        bytes.extend((json.len() as u32).to_le_bytes());
        bytes.extend(json);
        bytes.extend(b"abc");
        let source = temp.path().join("small.chmodel");
        let root = temp.path().join("installed");
        fs::write(&source, bytes).unwrap();
        (manifest, source, root)
    }

    #[cfg(windows)]
    #[test]
    fn read_only_digest_still_accepts_a_local_hardlink() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("resource.bin");
        let alias = temp.path().join("resource-alias.bin");
        fs::write(&original, b"abc").unwrap();
        fs::hard_link(&original, &alias).unwrap();
        assert_eq!(
            digest_file(&alias).unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn preseeded_staging_hardlink_cannot_truncate_its_other_name() {
        let temp = tempfile::tempdir().unwrap();
        let (manifest, source, root) = small_pack(&temp);
        let victim = temp.path().join("victim.txt");
        fs::write(&victim, b"keep this text").unwrap();
        BEFORE_OUTPUT_CREATE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new({
                let victim = victim.clone();
                move |path| fs::hard_link(&victim, path).unwrap()
            }));
        });
        assert!(import_authorized(&source, &root, std::slice::from_ref(&manifest)).is_err());
        assert_eq!(fs::read(victim).unwrap(), b"keep this text");
        assert!(!installed_path(&root, &manifest).exists());
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_destination_occupant_is_never_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let (manifest, source, root) = small_pack(&temp);
        AFTER_STAGING_VERIFIED.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|_, output, destination| {
                let writer_path = output.to_path_buf();
                let writer = std::thread::spawn(move || fs::write(writer_path, b"evil"));
                assert!(writer.join().unwrap().is_err());
                fs::create_dir(destination).unwrap();
                fs::write(destination.join("model.onnx"), b"occupant").unwrap();
            }));
        });
        assert!(import_authorized(&source, &root, std::slice::from_ref(&manifest)).is_err());
        assert_eq!(
            fs::read(installed_path(&root, &manifest).join("model.onnx")).unwrap(),
            b"occupant"
        );
    }

    #[cfg(windows)]
    #[test]
    fn replaced_staged_leaf_after_writers_close_is_not_promoted() {
        let temp = tempfile::tempdir().unwrap();
        let (manifest, source, root) = small_pack(&temp);
        AFTER_OUTPUTS_CLOSED.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|staging, output, _| {
                fs::rename(output, staging.join("displaced.bin")).unwrap();
                fs::write(output, b"abc").unwrap();
            }));
        });
        assert!(import_authorized(&source, &root, std::slice::from_ref(&manifest)).is_err());
        assert!(!installed_path(&root, &manifest).exists());
    }

    #[cfg(windows)]
    #[test]
    fn replacement_in_the_final_promotion_gap_is_detected_by_identity() {
        let temp = tempfile::tempdir().unwrap();
        let (manifest, source, root) = small_pack(&temp);
        BEFORE_PROMOTION.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|staging, output, _| {
                fs::rename(output, staging.join("displaced.bin")).unwrap();
                fs::write(output, b"abc").unwrap();
            }));
        });
        assert!(import_authorized(&source, &root, std::slice::from_ref(&manifest)).is_err());
        // The exact directory may have moved, but the caller never accepts
        // a different leaf even when its bytes match the catalog.
        assert_eq!(
            fs::read(installed_path(&root, &manifest).join("model.onnx")).unwrap(),
            b"abc"
        );
    }

    #[cfg(windows)]
    #[test]
    fn staging_directory_remains_pinned_through_promotion() {
        let temp = tempfile::tempdir().unwrap();
        let (manifest, source, root) = small_pack(&temp);
        AFTER_STAGING_VERIFIED.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|staging, _, _| {
                assert!(fs::rename(staging, staging.with_extension("moved")).is_err());
            }));
        });
        assert_eq!(
            import_authorized(&source, &root, std::slice::from_ref(&manifest)).unwrap(),
            manifest
        );
        assert_eq!(
            fs::read(installed_path(&root, &manifest).join("model.onnx")).unwrap(),
            b"abc"
        );
    }
    #[test]
    fn validated_import_is_atomic_idempotent_and_does_not_select_a_profile() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("installed");
        let mut manifest = catalog().remove(0);
        manifest.files = vec![PackFile {
            name: "model.onnx".into(),
            bytes: 3,
            sha256: format!("{:x}", Sha256::digest(b"abc")),
        }];
        let json = serde_json::to_vec(&manifest).unwrap();
        let mut bytes = MAGIC.to_vec();
        bytes.extend((json.len() as u32).to_le_bytes());
        bytes.extend(json);
        bytes.extend(b"abc");
        let source = temp.path().join("valid.chmodel");
        fs::write(&source, bytes).unwrap();
        for _ in 0..2 {
            assert_eq!(
                import_authorized(&source, &root, &[manifest.clone()]).unwrap(),
                manifest
            );
        }
        assert_eq!(
            fs::read(installed_path(&root, &manifest).join("model.onnx")).unwrap(),
            b"abc"
        );
        assert!(!root.join("active.json").exists());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
    #[test]
    fn corrupt_unknown_and_traversal_packs_preserve_existing_content() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("installed");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("active.json"), "previous").unwrap();
        for mode in ["unknown", "traversal", "corrupt", "truncated"] {
            let mut m = catalog().remove(0);
            m.files = vec![PackFile {
                name: "model.onnx".into(),
                bytes: 3,
                sha256: format!("{:x}", Sha256::digest(b"abc")),
            }];
            let authorized = vec![m.clone()];
            if mode == "unknown" {
                m.revision = "unknown".into();
            }
            if mode == "traversal" {
                m.files[0].name = "../escape.dll".into();
            }
            let json = serde_json::to_vec(&m).unwrap();
            let mut bytes = MAGIC.to_vec();
            bytes.extend((json.len() as u32).to_le_bytes());
            bytes.extend(json);
            bytes.extend(if mode == "truncated" {
                &b"ab"[..]
            } else {
                &b"bad"[..]
            });
            let source = temp.path().join(format!("{mode}.chmodel"));
            fs::write(&source, bytes).unwrap();
            assert!(import_authorized(&source, &root, &authorized).is_err());
            assert_eq!(
                fs::read_to_string(root.join("active.json")).unwrap(),
                "previous"
            );
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        }
    }
}
