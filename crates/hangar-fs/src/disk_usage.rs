//! Explorer: how much space each folder takes (owner decisions, 20 Nov 2026).
//!
//! Reads names, sizes and dates only: one directory listing per folder, never a
//! file's contents, and never a link or junction (a link is not followed, so
//! nothing is counted twice and nothing outside the drive is reached). Folders
//! that can't be listed are counted as skipped, not as errors.
//!
//! Sizes are logical file sizes (what the files say they hold), like Windows'
//! "Size". Hard-linked files are counted once per name.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

/// What one folder holds, everything below it included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FolderTotals {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// The newest file's modification time below this folder (ms since 1970).
    pub newest_ms: Option<i64>,
    /// Folders below this one that couldn't be listed (access denied, gone).
    pub skipped: u64,
}

impl FolderTotals {
    fn add(&mut self, other: &FolderTotals) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.files = self.files.saturating_add(other.files);
        self.folders = self.folders.saturating_add(other.folders);
        self.skipped = self.skipped.saturating_add(other.skipped);
        self.newest_ms = newest(self.newest_ms, other.newest_ms);
    }
}

fn newest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// One folder whose totals the caller asked to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredFolder {
    pub path: PathBuf,
    /// 0 for the folder the measurement started at.
    pub depth: u32,
    pub totals: FolderTotals,
}

/// Live counters a caller can read while a measurement runs.
#[derive(Debug, Default)]
pub struct MeasureCounters {
    pub files: AtomicU64,
    pub folders: AtomicU64,
    pub bytes: AtomicU64,
}

/// How a measurement runs.
pub struct MeasureOptions<'a> {
    /// Whether a folder's totals are reported to `on_folder`. The starting
    /// folder is always reported.
    pub keep: &'a (dyn Fn(&Path, u32, &FolderTotals) -> bool + Sync),
    /// Set to stop; the measurement returns `None` soon after.
    pub cancel: &'a AtomicBool,
    /// Threads per level for the first two levels (the rest run on the thread
    /// that reached them). At least 1.
    pub workers: usize,
    /// Ask Windows to give these threads background priority (CPU and disk),
    /// so measuring never makes the app or the PC feel slow.
    pub background_priority: bool,
}

/// One entry of a single folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: ListedKind,
    /// File size; 0 for folders and links.
    pub bytes: u64,
    pub modified_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedKind {
    File,
    Folder,
    /// A link or junction: shown, never followed.
    Link,
}

/// List one folder: names, kinds, sizes and dates. Links and junctions are
/// reported as links and never followed.
pub fn list_folder(dir: &Path) -> std::io::Result<Vec<ListedEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if file_type.is_symlink() {
            out.push(ListedEntry {
                name,
                path,
                kind: ListedKind::Link,
                bytes: 0,
                modified_ms: None,
            });
        } else if file_type.is_dir() {
            out.push(ListedEntry {
                name,
                path,
                kind: ListedKind::Folder,
                bytes: 0,
                modified_ms: None,
            });
        } else {
            let metadata = entry.metadata().ok();
            out.push(ListedEntry {
                name,
                path,
                kind: ListedKind::File,
                bytes: metadata.as_ref().map(|m| m.len()).unwrap_or(0),
                modified_ms: metadata.as_ref().and_then(modified_ms),
            });
        }
    }
    Ok(out)
}

fn modified_ms(metadata: &fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
}

/// Measure `root` and everything below it. Returns its totals, or `None` when
/// stopped (folders already reported to `on_folder` were fully measured, so
/// their totals are right).
pub fn measure_tree(
    root: &Path,
    options: &MeasureOptions<'_>,
    counters: &MeasureCounters,
    on_folder: &(dyn Fn(MeasuredFolder) + Sync),
) -> Option<FolderTotals> {
    let walker = Walker {
        options,
        counters,
        on_folder,
    };
    if options.background_priority {
        enter_background_priority();
    }
    let totals = walker.walk(root, 0);
    if options.background_priority {
        leave_background_priority();
    }
    let totals = totals?;
    on_folder(MeasuredFolder {
        path: root.to_path_buf(),
        depth: 0,
        totals,
    });
    Some(totals)
}

struct Walker<'a, 'b> {
    options: &'a MeasureOptions<'b>,
    counters: &'a MeasureCounters,
    on_folder: &'a (dyn Fn(MeasuredFolder) + Sync),
}

/// Levels whose subfolders are measured in parallel.
const PARALLEL_LEVELS: u32 = 2;

/// The deepest folder level measured (ROB-8). The walk goes one call deeper per
/// level, and a runaway chain thousands of levels deep (`a\\a\\a\\…`, reachable
/// through long paths) would overflow a thread's stack, which ends the process
/// with no message. Deeper folders count as skipped; no real project nests
/// anywhere near this.
const MAX_DEPTH: u32 = 256;

impl Walker<'_, '_> {
    fn stopped(&self) -> bool {
        self.options.cancel.load(Ordering::Relaxed)
    }

    /// Totals of everything inside `dir` (the folder itself not counted).
    fn walk(&self, dir: &Path, depth: u32) -> Option<FolderTotals> {
        if self.stopped() {
            return None;
        }
        let mut totals = FolderTotals::default();
        if depth >= MAX_DEPTH {
            totals.skipped = 1;
            return Some(totals);
        }
        let entries = match list_folder(dir) {
            Ok(entries) => entries,
            Err(_) => {
                totals.skipped = 1;
                return Some(totals);
            }
        };
        let mut subfolders = Vec::new();
        let mut local_files = 0u64;
        let mut local_bytes = 0u64;
        for entry in entries {
            match entry.kind {
                ListedKind::File => {
                    local_files += 1;
                    local_bytes = local_bytes.saturating_add(entry.bytes);
                    totals.newest_ms = newest(totals.newest_ms, entry.modified_ms);
                }
                ListedKind::Folder => subfolders.push(entry.path),
                ListedKind::Link => {}
            }
        }
        totals.files = local_files;
        totals.bytes = local_bytes;
        totals.folders = subfolders.len() as u64;
        self.counters
            .files
            .fetch_add(local_files, Ordering::Relaxed);
        self.counters
            .bytes
            .fetch_add(local_bytes, Ordering::Relaxed);
        self.counters
            .folders
            .fetch_add(subfolders.len() as u64, Ordering::Relaxed);

        let child_depth = depth + 1;
        let results: Vec<Option<(PathBuf, FolderTotals)>> =
            if depth < PARALLEL_LEVELS && self.options.workers > 1 && subfolders.len() > 1 {
                self.walk_parallel(&subfolders, child_depth)
            } else {
                subfolders
                    .iter()
                    .map(|path| self.walk(path, child_depth).map(|t| (path.clone(), t)))
                    .collect()
            };
        for result in results {
            let (path, child) = result?;
            if (self.options.keep)(&path, child_depth, &child) {
                (self.on_folder)(MeasuredFolder {
                    path,
                    depth: child_depth,
                    totals: child,
                });
            }
            totals.add(&child);
        }
        Some(totals)
    }

    fn walk_parallel(
        &self,
        subfolders: &[PathBuf],
        child_depth: u32,
    ) -> Vec<Option<(PathBuf, FolderTotals)>> {
        let next = AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<Option<FolderTotals>>>> = subfolders
            .iter()
            .map(|_| std::sync::Mutex::new(None))
            .collect();
        let workers = self.options.workers.min(subfolders.len()).max(1);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    if self.options.background_priority {
                        enter_background_priority();
                    }
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = subfolders.get(index) else {
                            break;
                        };
                        let result = self.walk(path, child_depth);
                        if let Ok(mut slot) = slots[index].lock() {
                            *slot = Some(result);
                        }
                    }
                });
            }
        });
        subfolders
            .iter()
            .zip(slots)
            .map(|(path, slot)| {
                let result = slot.into_inner().ok().flatten().flatten();
                result.map(|totals| (path.clone(), totals))
            })
            .collect()
    }
}

#[cfg(windows)]
fn enter_background_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    };
    // Lowers this thread's CPU, disk and memory priority. No buffers involved.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

#[cfg(windows)]
fn leave_background_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END,
    };
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
    }
}

#[cfg(not(windows))]
fn enter_background_priority() {}

#[cfg(not(windows))]
fn leave_background_priority() {}

/// One drive letter on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDrive {
    /// `C:`
    pub letter: String,
    pub label: String,
    pub file_system: String,
    /// `internal` (fixed, not on USB/SD), `external` (fixed but on USB, SD,
    /// FireWire) or `removable` (USB stick, card).
    pub connection: String,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

/// The local drive letters: network drives, CD/DVD and empty card readers are
/// left out. Reads only what Windows says about each drive.
#[cfg(windows)]
pub fn local_drives() -> Vec<LocalDrive> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    // Reads a bit mask; no buffers.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for index in 0..26u32 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = char::from(b'A' + index as u8);
        let root: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        if drive_letter_is_a_folder_alias(letter) {
            // A subst alias of a folder: the same files as its real drive, counted there.
            continue;
        }
        let mut free_to_caller = 0u64;
        let mut total = 0u64;
        // Out-pointers to locals; a removable drive with no media fails here.
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(
                root.as_ptr(),
                &mut free_to_caller,
                &mut total,
                std::ptr::null_mut(),
            )
        } != 0;
        if !space_ok && kind == DRIVE_REMOVABLE {
            continue;
        }
        let mut label = [0u16; 261];
        let mut file_system = [0u16; 261];
        // Fixed-size local buffers with their lengths passed in.
        let volume_ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                file_system.as_mut_ptr(),
                file_system.len() as u32,
            )
        } != 0;
        let text = |buffer: &[u16]| {
            let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
            String::from_utf16_lossy(&buffer[..end])
        };
        let connection = if kind == DRIVE_REMOVABLE {
            "removable"
        } else if drive_is_on_external_bus(letter) {
            "external"
        } else {
            "internal"
        };
        drives.push(LocalDrive {
            letter: format!("{letter}:"),
            label: if volume_ok {
                text(&label)
            } else {
                String::new()
            },
            file_system: if volume_ok {
                text(&file_system)
            } else {
                String::new()
            },
            connection: connection.to_string(),
            total_bytes: space_ok.then_some(total),
            free_bytes: space_ok.then_some(free_to_caller),
        });
    }
    drives
}

/// Whether a letter is a `subst` alias of a folder on another drive. Windows
/// names such a letter's target `\??\C:\...`; a real volume is `\Device\...`.
#[cfg(windows)]
fn drive_letter_is_a_folder_alias(letter: char) -> bool {
    use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;
    let name: Vec<u16> = format!("{letter}:")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut target = [0u16; 1024];
    // Fixed-size local buffer with its length passed in.
    let written =
        unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
    if written == 0 {
        return false;
    }
    let end = target.iter().position(|c| *c == 0).unwrap_or(target.len());
    String::from_utf16_lossy(&target[..end]).starts_with(r"\??\")
}

#[cfg(not(windows))]
pub fn local_drives() -> Vec<LocalDrive> {
    Vec::new()
}

/// Whether Windows says the disk behind this letter hangs off USB, SD/MMC or
/// FireWire. A USB disk often reports itself as "fixed", so the drive type
/// alone can't tell (owner decision, 20 Nov 2026: measure only internal drives
/// on its own). Opens the volume with no read or write access.
#[cfg(windows)]
fn drive_is_on_external_bus(letter: char) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BusType1394, BusTypeMmc, BusTypeSd, BusTypeUsb, CreateFileW, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY,
        STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let device: Vec<u16> = format!("\\\\.\\{letter}:")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // Desired access 0: only device attributes can be queried, nothing read.
    let handle = unsafe {
        CreateFileW(
            device.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut buffer = [0u8; 1024];
    let mut returned = 0u32;
    // Input/output buffers are locals with their sizes passed in.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&query as *const STORAGE_PROPERTY_QUERY).cast(),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    } != 0;
    unsafe {
        CloseHandle(handle);
    }
    if !ok || (returned as usize) < std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return false;
    }
    // The buffer is larger than the descriptor and was filled by Windows.
    let descriptor: STORAGE_DEVICE_DESCRIPTOR =
        unsafe { std::ptr::read_unaligned(buffer.as_ptr().cast()) };
    [BusTypeUsb, BusTypeSd, BusTypeMmc, BusType1394].contains(&descriptor.BusType)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn write(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn measures_every_level_and_reports_only_what_the_caller_keeps() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(&root.join("a.txt"), 10);
        write(&root.join("big/one.bin"), 1000);
        write(&root.join("big/deep/two.bin"), 2000);
        write(&root.join("small/three.txt"), 5);
        fs::create_dir_all(root.join("empty")).unwrap();

        let keep = |_: &Path, _: u32, totals: &FolderTotals| totals.bytes >= 1000;
        let cancel = AtomicBool::new(false);
        let options = MeasureOptions {
            keep: &keep,
            cancel: &cancel,
            workers: 3,
            background_priority: false,
        };
        let counters = MeasureCounters::default();
        let seen = Mutex::new(Vec::new());
        let totals = measure_tree(root, &options, &counters, &|folder| {
            seen.lock().unwrap().push(folder)
        })
        .unwrap();

        assert_eq!(totals.bytes, 3015);
        assert_eq!(totals.files, 4);
        assert_eq!(totals.folders, 4);
        assert_eq!(counters.bytes.load(Ordering::Relaxed), 3015);
        let seen = seen.into_inner().unwrap();
        let names: Vec<String> = seen
            .iter()
            .map(|folder| {
                folder
                    .path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect();
        assert!(names.contains(&"big".to_string()));
        assert!(names.iter().any(|name| name.ends_with("deep")));
        assert!(!names.contains(&"small".to_string()));
        assert!(!names.contains(&"empty".to_string()));
        // The starting folder is always reported, last, with the full totals.
        assert_eq!(seen.last().unwrap().depth, 0);
        assert_eq!(seen.last().unwrap().totals.bytes, 3015);
        let big = seen.iter().find(|f| f.path.ends_with("big")).unwrap();
        assert_eq!(big.totals.bytes, 3000);
        assert_eq!(big.totals.files, 2);
        assert_eq!(big.totals.folders, 1);
    }

    /// ROB-8: a folder chain far deeper than any project never overflows the
    /// stack: the levels past the limit count as skipped.
    #[cfg(windows)]
    #[test]
    fn a_runaway_deep_folder_chain_is_measured_without_crashing() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::path::PathBuf::from(format!(r"\\?\{}", dir.path().display()));
        let mut deepest = root.clone();
        for _ in 0..(MAX_DEPTH + 40) {
            deepest.push("a");
        }
        std::fs::create_dir_all(&deepest).unwrap();
        std::fs::write(deepest.join("f.txt"), b"x").unwrap();
        // The stack a worker thread gets (2 MB): no overflow.
        let totals = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                measure_tree(
                    &root,
                    &options_owned(),
                    &MeasureCounters::default(),
                    &|_| {},
                )
            })
            .unwrap()
            .join()
            .expect("no stack overflow");
        let totals = totals.expect("measured");
        assert!(totals.skipped > 0);
        assert_eq!(totals.files, 0, "the file past the limit isn't counted");
    }

    #[cfg(windows)]
    fn keep_none(_: &Path, _: u32, _: &FolderTotals) -> bool {
        false
    }

    #[cfg(windows)]
    fn options_owned() -> MeasureOptions<'static> {
        static CANCEL: AtomicBool = AtomicBool::new(false);
        MeasureOptions {
            keep: &keep_none,
            cancel: &CANCEL,
            workers: 2,
            background_priority: false,
        }
    }

    #[test]
    fn a_stopped_measurement_reports_nothing_half_counted() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("x/y.txt"), 3);
        let keep = |_: &Path, _: u32, _: &FolderTotals| true;
        let cancel = AtomicBool::new(true);
        let options = MeasureOptions {
            keep: &keep,
            cancel: &cancel,
            workers: 2,
            background_priority: false,
        };
        let seen = Mutex::new(0usize);
        let result = measure_tree(dir.path(), &options, &MeasureCounters::default(), &|_| {
            *seen.lock().unwrap() += 1
        });
        assert!(result.is_none());
        assert_eq!(*seen.lock().unwrap(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_listed_as_a_link_and_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("real/file.bin"), 500);
        let link = dir.path().join("jump");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(dir.path().join("real"))
            .output()
            .unwrap();
        if !status.status.success() {
            return;
        }
        let listed = list_folder(dir.path()).unwrap();
        let jump = listed.iter().find(|entry| entry.name == "jump").unwrap();
        assert_eq!(jump.kind, ListedKind::Link);
        let keep = |_: &Path, _: u32, _: &FolderTotals| false;
        let cancel = AtomicBool::new(false);
        let options = MeasureOptions {
            keep: &keep,
            cancel: &cancel,
            workers: 1,
            background_priority: false,
        };
        let totals =
            measure_tree(dir.path(), &options, &MeasureCounters::default(), &|_| {}).unwrap();
        assert_eq!(totals.bytes, 500, "the junction's target is counted once");
    }

    #[test]
    fn this_pc_lists_its_local_drives_without_network_ones() {
        for drive in local_drives() {
            eprintln!("{drive:?}");
            assert!(drive.letter.ends_with(':'));
            assert!(matches!(
                drive.connection.as_str(),
                "internal" | "external" | "removable"
            ));
        }
    }
}
