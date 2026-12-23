use std::fs::File;

/// Physical accounting sampled from the same handle used to confirm duplicate contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Footprint {
    pub(super) volume: u64,
    pub(super) object: u64,
    pub(super) links: u64,
    pub(super) allocated: u64,
}

#[cfg(windows)]
pub(super) fn inspect(file: &File) -> Option<Footprint> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileStandardInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_STANDARD_INFO,
    };
    let handle = file.as_raw_handle() as _;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut standard = FILE_STANDARD_INFO::default();
    // Both fixed-size output buffers and the borrowed file handle remain valid for these calls.
    unsafe {
        if GetFileInformationByHandle(handle, &mut info) == 0
            || GetFileInformationByHandleEx(
                handle,
                FileStandardInfo,
                (&mut standard as *mut FILE_STANDARD_INFO).cast(),
                std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
            ) == 0
        {
            return None;
        }
    }
    let object = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if object == 0 || standard.NumberOfLinks == 0 || standard.DeletePending {
        return None;
    }
    Some(Footprint {
        volume: u64::from(info.dwVolumeSerialNumber),
        object,
        links: u64::from(standard.NumberOfLinks),
        allocated: u64::try_from(standard.AllocationSize).ok()?,
    })
}

#[cfg(unix)]
pub(super) fn inspect(file: &File) -> Option<Footprint> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    (meta.nlink() > 0).then_some(Footprint {
        volume: meta.dev(),
        object: meta.ino(),
        links: meta.nlink(),
        allocated: meta.blocks().checked_mul(512)?,
    })
}

#[cfg(not(any(windows, unix)))]
pub(super) fn inspect(_: &File) -> Option<Footprint> {
    None
}

/// The caller supplies one observation per distinct, confirmed path, after
/// deduplicating overlapping project memberships.
pub(super) fn reclaimable(files: impl Iterator<Item = Footprint>) -> u64 {
    struct Copy {
        first: Footprint,
        names: u64,
        consistent: bool,
    }
    let mut copies = std::collections::HashMap::new();
    for file in files {
        let copy = copies.entry((file.volume, file.object)).or_insert(Copy {
            first: file,
            names: 0,
            consistent: true,
        });
        copy.names += 1;
        copy.consistent &= copy.first == file;
    }
    let mut removable = 0_u64;
    let mut largest = 0;
    let mut outside_link = false;
    for copy in copies.into_values().filter(|copy| copy.consistent) {
        if copy.names == copy.first.links {
            removable = removable.saturating_add(copy.first.allocated);
            largest = largest.max(copy.first.allocated);
        } else if copy.names < copy.first.links {
            // This identity survives removing every presented name. Keep a
            // presented path to it and all fully covered copies can be freed.
            outside_link = true;
        }
    }
    removable.saturating_sub(if outside_link { 0 } else { largest })
}
