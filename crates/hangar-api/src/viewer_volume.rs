//! Which drive a Viewer file is on.
//!
//! The Viewer keeps its own records of a file outside your projects: the old
//! copies in Code Hangar's `old-copies` folder, the save journal and the draft.
//! They used to be keyed by the file's full path, drive letter included, so two
//! removable drives that Windows gave the same letter (`E:`) shared one chain of
//! old copies, one journal and one draft. Now every one of them is keyed by the
//! drive itself plus the path on that drive:
//!
//! - key: `drive:<ID>|\notes\plan.md` (with `exact-case:` before the path under
//!   a folder that tells letter case apart);
//! - old copies: `<data>\old-copies\vol-<ID>\notes\plan.old.md` (under an
//!   `exact-<hash>` branch first for such a folder).
//!
//! `<ID>` is the drive's volume serial number (`GetVolumeInformationW` on the
//! root `GetVolumePathNameW` finds, eight hex digits). It is written on the
//! drive itself when it is formatted, so it stays the same when Windows gives
//! the drive another letter or it is plugged into another PC, and two drives
//! only share one if one was cloned from the other. A volume GUID
//! (`\\?\Volume{…}`) was not chosen: Windows' mount manager makes it up per PC,
//! so the same drive gets a new one on another PC or after its record is
//! cleared, and Code Hangar would lose the drive's history. A mounted folder
//! (a drive shown inside a folder, `C:\mnt\usb`) is its own drive with its own
//! serial, and its path is taken from that folder down.
//!
//! When Code Hangar can't tell which drive a file is on (the serial can't be
//! read, or it is 0, or the path is on a network drive, or its drive letter
//! stands for a folder, as `subst` makes, so the same file has a second path
//! and would get a second key) nothing new is kept for
//! it: saves and drafts are refused with [`DRIVE_UNKNOWN`] (fail closed). A
//! network path (`\\server\share`) was never ambiguous, so its old copies stay
//! mirrored under `UNC\server\share` as before; the Viewer doesn't edit
//! network files anyway.
//!
//! Records kept before this change (keyed by the drive letter) are still found,
//! listed and usable, marked as from an earlier layout; see `standalone_doc`.

use std::path::{Component, Path, PathBuf, Prefix};

/// Starts a key made from a drive and the path on that drive.
pub(crate) const DRIVE_MARK: &str = "drive:";

/// Why Code Hangar keeps nothing for a file whose drive it can't tell.
pub(crate) const DRIVE_UNKNOWN: &str =
    "Code Hangar can't tell which drive this file is on, so it won't keep drafts or old copies of it";

/// One drive: its serial number as eight hex digits, and its root as Windows
/// names it (`E:\`, or the folder a drive is mounted in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Drive {
    pub(crate) id: String,
    pub(crate) root: PathBuf,
}

/// What Code Hangar knows about the drive a path is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DriveOf {
    Known(Drive),
    /// `\\server\share\…`: never ambiguous, keyed by its path as before.
    Network,
    /// Anything Code Hangar can't tell apart: nothing new is kept for it.
    Unknown,
}

#[cfg(test)]
type Provider = std::rc::Rc<dyn Fn(&Path) -> DriveOf>;

#[cfg(test)]
thread_local! {
    static PROVIDER: std::cell::RefCell<Option<Provider>> = const { std::cell::RefCell::new(None) };
}

/// Tests stand in for Windows: while the guard lives, this thread asks
/// `provider` which drive a path is on. No real or virtual disk is needed to
/// show two drives that share a letter.
#[cfg(test)]
pub(crate) struct ProviderGuard(Option<Provider>);

#[cfg(test)]
pub(crate) fn use_provider(provider: impl Fn(&Path) -> DriveOf + 'static) -> ProviderGuard {
    let previous = PROVIDER.with(|cell| cell.replace(Some(std::rc::Rc::new(provider))));
    ProviderGuard(previous)
}

#[cfg(test)]
impl Drop for ProviderGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        PROVIDER.with(|cell| *cell.borrow_mut() = previous);
    }
}

/// The drive `path` is on.
pub(crate) fn drive_of(path: &Path) -> DriveOf {
    #[cfg(test)]
    {
        if let Some(provider) = PROVIDER.with(|cell| cell.borrow().clone()) {
            return provider(path);
        }
    }
    system_drive_of(path)
}

/// `\\?\C:\x` → `C:\x`; anything else as it is.
fn without_verbatim_disk(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") && !rest.starts_with("unc\\") => {
            PathBuf::from(rest)
        }
        _ => path.to_path_buf(),
    }
}

/// True for `\\server\share\…` (and its `\\?\UNC\` form).
pub(crate) fn is_network_path(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// What a drive letter stands for, from the first name `QueryDosDeviceW`
/// gives for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum DosDevice {
    /// A device (`\Device\HarddiskVolume3`): a real drive.
    Device,
    /// A folder (`\??\C:\work`), as `subst` makes: the same files are also
    /// reached by their real path, so the drive letter's path on the drive
    /// isn't the file's.
    Folder,
    /// Nothing could be read.
    Unreadable,
}

/// Read the first name of a `QueryDosDeviceW` answer (a list of names, each
/// ending in NUL, the list ending in another NUL).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn dos_device_of(answer: &[u16]) -> DosDevice {
    let first = answer.split(|unit| *unit == 0).next().unwrap_or_default();
    if first.is_empty() {
        return DosDevice::Unreadable;
    }
    if String::from_utf16_lossy(first).starts_with(r"\??\") {
        DosDevice::Folder
    } else {
        DosDevice::Device
    }
}

/// The drive letter a path starts with (`E:\…` or `\\?\E:\…`).
#[cfg_attr(not(windows), allow(dead_code))]
fn drive_letter(path: &Path) -> Option<char> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(char::from(letter).to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
type DosProvider = std::rc::Rc<dyn Fn(char) -> Vec<u16>>;

#[cfg(test)]
thread_local! {
    static DOS_PROVIDER: std::cell::RefCell<Option<DosProvider>> = const { std::cell::RefCell::new(None) };
}

/// Tests stand in for `QueryDosDeviceW`: while the guard lives, this thread
/// gets `answer` for any drive letter. No `subst` drive is needed.
#[cfg(test)]
pub(crate) struct DosProviderGuard(Option<DosProvider>);

#[cfg(test)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn use_dos_provider(answer: impl Fn(char) -> Vec<u16> + 'static) -> DosProviderGuard {
    let previous = DOS_PROVIDER.with(|cell| cell.replace(Some(std::rc::Rc::new(answer))));
    DosProviderGuard(previous)
}

#[cfg(test)]
impl Drop for DosProviderGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        DOS_PROVIDER.with(|cell| *cell.borrow_mut() = previous);
    }
}

/// What the drive letter `letter` stands for.
#[cfg(windows)]
fn dos_device(letter: char) -> DosDevice {
    use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;
    #[cfg(test)]
    {
        if let Some(provider) = DOS_PROVIDER.with(|cell| cell.borrow().clone()) {
            return dos_device_of(&provider(letter));
        }
    }
    let name: Vec<u16> = format!("{letter}:").encode_utf16().chain([0]).collect();
    let mut answer = vec![0u16; 4096];
    // SAFETY: `name` is NUL-terminated; `answer` is a writable buffer of the
    // length passed.
    let written =
        unsafe { QueryDosDeviceW(name.as_ptr(), answer.as_mut_ptr(), answer.len() as u32) };
    if written == 0 {
        return DosDevice::Unreadable;
    }
    answer.truncate(written as usize);
    dos_device_of(&answer)
}

#[cfg(windows)]
fn system_drive_of(path: &Path) -> DriveOf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};
    if is_network_path(path) {
        return DriveOf::Network;
    }
    let plain = without_verbatim_disk(path);
    // A mapped network drive is refused before any call that could reach it.
    if !hangar_fs::local_metadata_probe_allowed(&plain) {
        return DriveOf::Unknown;
    }
    // A drive letter that stands for a folder (`subst`) would key the file by
    // its path below that folder, while its real path gives another key for
    // the same file: such a drive isn't told (fails closed), nor is a letter
    // whose meaning can't be read.
    if let Some(letter) = drive_letter(&plain) {
        if dos_device(letter) != DosDevice::Device {
            return DriveOf::Unknown;
        }
    }
    let wide: Vec<u16> = plain
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut root = vec![0u16; 1024];
    // SAFETY: `wide` is NUL-terminated; `root` is a writable buffer of the
    // length passed.
    let found = unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    if found == 0 {
        return DriveOf::Unknown;
    }
    let length = root
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(root.len());
    root.truncate(length);
    let mut root_z = root.clone();
    root_z.push(0);
    let mut serial: u32 = 0;
    // SAFETY: `root_z` is NUL-terminated; only the serial is asked for, the
    // other out-pointers are null with zero lengths.
    let read = unsafe {
        GetVolumeInformationW(
            root_z.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if read == 0 || serial == 0 {
        return DriveOf::Unknown;
    }
    let root = without_verbatim_disk(&PathBuf::from(std::ffi::OsString::from_wide(&root)));
    DriveOf::Known(Drive {
        id: format!("{serial:08X}"),
        root,
    })
}

#[cfg(not(windows))]
fn system_drive_of(path: &Path) -> DriveOf {
    use std::os::unix::fs::MetadataExt;
    if is_network_path(path) {
        return DriveOf::Network;
    }
    match path
        .ancestors()
        .find_map(|ancestor| std::fs::metadata(ancestor).ok())
    {
        Some(metadata) => DriveOf::Known(Drive {
            id: format!("DEV{:X}", metadata.dev()),
            root: PathBuf::from("/"),
        }),
        None => DriveOf::Unknown,
    }
}

fn same_component(left: Component<'_>, right: Component<'_>) -> bool {
    match (left, right) {
        (Component::Prefix(left), Component::Prefix(right)) => {
            let letter = |kind: Prefix<'_>| match kind {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    Some(letter.to_ascii_uppercase())
                }
                _ => None,
            };
            match (letter(left.kind()), letter(right.kind())) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            }
        }
        (Component::RootDir, Component::RootDir) => true,
        (Component::Normal(left), Component::Normal(right)) => {
            left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

/// `path` below `root` (`E:\notes\plan.md` below `E:\` → `notes\plan.md`),
/// spelled as in `path`. None when `path` isn't below `root`, or holds `.` or
/// `..`.
pub(crate) fn below_root(path: &Path, root: &Path) -> Option<PathBuf> {
    let path = without_verbatim_disk(path);
    let root = without_verbatim_disk(root);
    let mut parts = path.components();
    for root_part in root.components() {
        if !same_component(root_part, parts.next()?) {
            return None;
        }
    }
    let mut below = PathBuf::new();
    for part in parts {
        match part {
            Component::Normal(name) => below.push(name),
            _ => return None,
        }
    }
    Some(below)
}

/// The drive and the path on it, for a path whose drive Code Hangar can tell.
pub(crate) fn drive_and_path(path: &Path) -> Option<(String, PathBuf)> {
    match drive_of(path) {
        DriveOf::Known(drive) => Some((drive.id.clone(), below_root(path, &drive.root)?)),
        DriveOf::Network | DriveOf::Unknown => None,
    }
}

/// The key of the file `spelled` (the path as Code Hangar shows it, or its
/// exact spelling under a case-sensitive folder): `drive:<ID>|` then
/// `exact-case:` when `exact_mark` is given, then `\` and the path on the
/// drive. None when the drive can't be told (fail closed).
pub(crate) fn drive_key(spelled: &Path, exact_mark: Option<&str>) -> Option<String> {
    let (id, below) = drive_and_path(spelled)?;
    let below = below.to_string_lossy().replace('/', "\\");
    Some(format!(
        "{DRIVE_MARK}{id}|{}\\{below}",
        exact_mark.unwrap_or("")
    ))
}

/// True for a key made by [`drive_key`]; false for one keyed by the drive
/// letter (an earlier layout).
pub(crate) fn is_drive_key(key: &str) -> bool {
    key.starts_with(DRIVE_MARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(id: &'static str, root: &'static str) -> impl Fn(&Path) -> DriveOf {
        move |_| {
            DriveOf::Known(Drive {
                id: id.to_string(),
                root: PathBuf::from(root),
            })
        }
    }

    #[test]
    fn the_key_names_the_drive_not_its_letter() {
        let _guard = use_provider(fake("1A2B3C4D", r"E:\"));
        assert_eq!(
            drive_key(Path::new(r"E:\Notes\plan.md"), None).as_deref(),
            Some(r"drive:1A2B3C4D|\Notes\plan.md")
        );
        assert_eq!(
            drive_key(Path::new(r"\\?\e:\Notes\plan.md"), Some("exact-case:")).as_deref(),
            Some(r"drive:1A2B3C4D|exact-case:\Notes\plan.md")
        );
        // Another drive given the same letter gets another key.
        let _other = use_provider(fake("99887766", r"E:\"));
        assert_eq!(
            drive_key(Path::new(r"E:\Notes\plan.md"), None).as_deref(),
            Some(r"drive:99887766|\Notes\plan.md")
        );
    }

    #[test]
    fn a_drive_in_a_folder_keys_from_that_folder_down() {
        let _guard = use_provider(fake("0000ABCD", r"C:\mnt\usb\"));
        assert_eq!(
            drive_key(Path::new(r"c:\MNT\usb\docs\a.md"), None).as_deref(),
            Some(r"drive:0000ABCD|\docs\a.md")
        );
        // A path that isn't below the root the drive reports is refused.
        assert_eq!(drive_key(Path::new(r"C:\other\a.md"), None), None);
        assert_eq!(drive_key(Path::new(r"C:\mnt\usb\..\a.md"), None), None);
    }

    #[test]
    fn a_drive_code_hangar_cant_tell_keeps_nothing() {
        let _guard = use_provider(|_| DriveOf::Unknown);
        assert_eq!(drive_key(Path::new(r"E:\plan.md"), None), None);
        let _network = use_provider(|_| DriveOf::Network);
        assert_eq!(drive_key(Path::new(r"\\server\share\plan.md"), None), None);
    }

    #[test]
    fn network_paths_are_told_apart_by_their_form() {
        assert!(is_network_path(Path::new(r"\\server\share\a.md")));
        assert!(is_network_path(Path::new(r"\\?\UNC\server\share\a.md")));
        assert!(!is_network_path(Path::new(r"C:\a.md")));
        assert!(!is_network_path(Path::new(r"\\?\C:\a.md")));
    }

    fn wide(names: &[&str]) -> Vec<u16> {
        let mut answer = Vec::new();
        for name in names {
            answer.extend(name.encode_utf16());
            answer.push(0);
        }
        answer.push(0);
        answer
    }

    /// B1: what `QueryDosDeviceW` says a drive letter stands for.
    #[test]
    fn a_drive_letter_that_stands_for_a_folder_is_told_apart() {
        assert_eq!(
            dos_device_of(&wide(&[r"\Device\HarddiskVolume3"])),
            DosDevice::Device
        );
        assert_eq!(
            dos_device_of(&wide(&[r"\??\C:\work\drive"])),
            DosDevice::Folder
        );
        // Only the first name counts (the one in use).
        assert_eq!(
            dos_device_of(&wide(&[r"\??\C:\work", r"\Device\HarddiskVolume3"])),
            DosDevice::Folder
        );
        assert_eq!(dos_device_of(&[]), DosDevice::Unreadable);
        assert_eq!(dos_device_of(&[0, 0]), DosDevice::Unreadable);
        assert_eq!(drive_letter(Path::new(r"s:\x.md")), Some('S'));
        assert_eq!(drive_letter(Path::new(r"\\?\s:\x.md")), Some('S'));
        assert_eq!(drive_letter(Path::new(r"\\server\share\x.md")), None);
    }

    /// B1: a file on a `subst` drive (a letter that stands for a folder) is
    /// on a drive Code Hangar can't tell, so nothing is kept for it and it
    /// isn't edited; the same folder by its real drive is told as before.
    #[cfg(windows)]
    #[test]
    fn a_subst_drive_is_not_told() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.md");
        {
            let _subst = use_dos_provider(|letter| wide(&[&format!(r"\??\{letter}:\work")]));
            assert_eq!(drive_of(&file), DriveOf::Unknown);
            assert_eq!(drive_key(&file, None), None);
        }
        {
            let _unread = use_dos_provider(|_| Vec::new());
            assert_eq!(drive_of(&file), DriveOf::Unknown);
        }
        let _device = use_dos_provider(|_| wide(&[r"\Device\HarddiskVolume3"]));
        assert!(matches!(drive_of(&file), DriveOf::Known(_)));
    }

    /// The real drive this test runs on has a serial Code Hangar can read.
    #[cfg(windows)]
    #[test]
    fn the_drive_of_a_real_folder_is_known() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.md");
        match drive_of(&file) {
            DriveOf::Known(drive) => {
                assert_eq!(drive.id.len(), 8, "{drive:?}");
                assert!(below_root(&file, &drive.root).is_some(), "{drive:?}");
            }
            other => panic!("the temp folder's drive wasn't told: {other:?}"),
        }
    }
}
