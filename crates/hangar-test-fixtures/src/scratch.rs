//! Identity-bound scratch for tests that write fixed fixture filenames.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hangar_fs::inspect_path_identity;
#[cfg(windows)]
use hangar_fs::{
    open_local_directory_ancestor_chain_pinned_no_recall, open_local_directory_pinned_no_recall,
};

const MARKER: &str = ".codehangar-test-owner";

pub struct ScratchDir {
    dir: Option<tempfile::TempDir>,
    root_pins: Vec<File>,
    leaf_pin: Option<File>,
    leaf_id: (String, String),
    marker_id: (String, String),
    deletion_started: bool,
}

impl ScratchDir {
    /// `root` must already exist as a direct-local directory. Tempfile creates
    /// a cryptographically random leaf exclusively; a pre-existing junction can
    /// never be adopted as the scratch directory.
    pub fn in_root(root: &Path, prefix: &str) -> io::Result<Self> {
        if prefix.is_empty()
            || !prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid scratch prefix",
            ));
        }
        let root_pins = pin_root(root)?;
        let dir = tempfile::Builder::new().prefix(prefix).tempdir_in(root)?;
        let leaf_pin = pin_leaf(dir.path())?;
        let leaf_id = stable_id(dir.path())?;
        let marker_path = dir.path().join(MARKER);
        let mut marker = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker_path)?;
        marker.write_all(dir.path().file_name().unwrap().to_string_lossy().as_bytes())?;
        marker.sync_all()?;
        let marker_id = stable_id(&marker_path)?;
        Ok(Self {
            dir: Some(dir),
            root_pins,
            leaf_pin: Some(leaf_pin),
            leaf_id,
            marker_id,
            deletion_started: false,
        })
    }

    pub fn path(&self) -> &Path {
        self.dir.as_ref().expect("scratch directory is open").path()
    }

    pub fn close(mut self) -> io::Result<()> {
        self.close_inner()
    }

    fn close_inner(&mut self) -> io::Result<()> {
        let Some(dir) = self.dir.as_ref() else {
            return Ok(());
        };
        let path = dir.path().to_path_buf();
        let mut last_error = None;
        for attempt in 0..20 {
            let same_leaf = stable_id(&path).ok().as_ref() == Some(&self.leaf_id);
            let same_marker = self.deletion_started
                || stable_id(&path.join(MARKER)).ok().as_ref() == Some(&self.marker_id);
            if !same_leaf || !same_marker {
                let dir = self.dir.take().unwrap();
                std::mem::forget(dir); // identity changed: leave the path for manual inspection
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "scratch identity changed; cleanup refused",
                ));
            }
            if !self.deletion_started {
                if let Err(error) = clear_readonly_no_follow(&path) {
                    let dir = self.dir.take().unwrap();
                    std::mem::forget(dir);
                    return Err(error);
                }
                self.deletion_started = true;
            }
            self.leaf_pin.take(); // Windows cannot remove the held leaf until this handle closes.
            match fs::remove_dir_all(&path) {
                Ok(()) => {
                    let dir = self.dir.take().unwrap();
                    std::mem::forget(dir); // the exact owned leaf has already been removed
                    let _ = self.root_pins.len(); // pins live through the last path operation
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
            if attempt < 19 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let dir = self.dir.take().unwrap();
        std::mem::forget(dir); // never let TempDir retry without our identity check
        Err(last_error.unwrap())
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = self.close_inner();
    }
}

/// Create a fixed QA root only beneath a verified and pinned direct-local parent.
/// Existing directories are accepted only after the same no-follow proof.
pub fn ensure_plain_child(parent: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid QA directory name",
        ));
    }
    let _pins = pin_root(parent)?;
    let child = parent.join(name);
    match fs::create_dir(&child) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let _pin = pin_leaf(&child)?;
    stable_id(&child)?;
    Ok(child)
}

fn stable_id(path: &Path) -> io::Result<(String, String)> {
    let identity = inspect_path_identity(path);
    if identity.is_reparse || identity.is_symlink || identity.inaccessible {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch path is not direct-local",
        ));
    }
    #[cfg(windows)]
    match (identity.volume_id, identity.inode_key) {
        (Some(volume), Some(inode)) => Ok((volume, inode)),
        _ => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch identity is unavailable",
        )),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path)?;
        Ok((metadata.dev().to_string(), metadata.ino().to_string()))
    }
}

#[cfg(windows)]
fn pin_root(root: &Path) -> io::Result<Vec<File>> {
    open_local_directory_ancestor_chain_pinned_no_recall(root)
}

#[cfg(windows)]
fn pin_leaf(leaf: &Path) -> io::Result<File> {
    open_local_directory_pinned_no_recall(leaf)
}

#[cfg(unix)]
fn pin_root(root: &Path) -> io::Result<Vec<File>> {
    let mut chain = root
        .ancestors()
        .filter(|part| !part.as_os_str().is_empty())
        .collect::<Vec<_>>();
    chain.reverse();
    let mut pins = Vec::with_capacity(chain.len());
    for part in chain {
        pins.push(pin_leaf(part)?);
    }
    Ok(pins)
}

#[cfg(unix)]
fn pin_leaf(leaf: &Path) -> io::Result<File> {
    let meta = fs::symlink_metadata(leaf)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch ancestor is not a plain directory",
        ));
    }
    File::open(leaf)
}

fn clear_readonly_no_follow(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    let identity = inspect_path_identity(path);
    if identity.is_reparse || identity.is_symlink {
        // Do not traverse it. TempDir removes the link entry itself; this pass
        // only clears read-only bits on ordinary descendants.
        return Ok(());
    }
    if identity.inaccessible {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch child is inaccessible",
        ));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            clear_readonly_no_follow(&entry?.path())?;
        }
    } else if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_leaf_is_unique_and_removed_only_with_its_marker() {
        let root = tempfile::tempdir().unwrap();
        let first = ScratchDir::in_root(root.path(), "fixture-").unwrap();
        let second = ScratchDir::in_root(root.path(), "fixture-").unwrap();
        assert_ne!(first.path(), second.path());
        let first_path = first.path().to_path_buf();
        first.close().unwrap();
        assert!(!first_path.exists());
        assert!(second.path().exists());
    }

    #[cfg(windows)]
    #[test]
    fn prepositioned_junction_root_is_refused_without_writing_through_it() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let link = root.path().join("linked-qa-root");
        fs::create_dir(&target).unwrap();
        let status = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "junction fixture could not be made");
        assert!(ScratchDir::in_root(&link, "fixture-").is_err());
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        fs::remove_dir(&link).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_removes_an_inner_junction_without_touching_its_target() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("sentinel.txt"), b"untouched").unwrap();
        let scratch = ScratchDir::in_root(parent.path(), "fixture-").unwrap();
        let root = scratch.path().to_path_buf();
        let link = root.join("junction");
        let status = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .creation_flags(0x0800_0000)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        scratch.close().unwrap();
        assert!(!root.exists());
        assert_eq!(fs::read(target.join("sentinel.txt")).unwrap(), b"untouched");
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_retries_a_temporarily_held_file_without_adopting_another_leaf() {
        use std::os::windows::fs::OpenOptionsExt;

        let parent = tempfile::tempdir().unwrap();
        let scratch = ScratchDir::in_root(parent.path(), "fixture-").unwrap();
        let root = scratch.path().to_path_buf();
        let busy = root.join("busy.txt");
        fs::write(&busy, b"owned").unwrap();
        let held = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&busy)
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            drop(held);
        });
        scratch.close().unwrap();
        release.join().unwrap();
        assert!(!root.exists());
    }
}
