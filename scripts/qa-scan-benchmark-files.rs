//! Ownership and verified cleanup of new QA directories. No pre-existing path
//! can become an OwnedDirectory; all data paths remain under its native-validated root.
use std::fs;
use std::path::{Component, Path, PathBuf};

pub struct OwnedDirectory {
    pub path: PathBuf,
    parent: PathBuf,
    volume: String,
    inode: String,
}

fn validated_directory(path: &Path) -> Result<PathBuf, String> {
    hangar_fs::validate_local_scan_root(path).map_err(|error| error.to_string())?;
    let resolved = fs::canonicalize(path).map_err(|error| error.to_string())?;
    // Repeat the existing native reparse/ancestor gate after resolving for the
    // containment comparison. Never canonicalize an unvalidated path.
    hangar_fs::validate_local_scan_root(path).map_err(|error| error.to_string())?;
    Ok(resolved)
}

impl OwnedDirectory {
    pub fn create(parent: &Path, prefix: &str) -> Result<Self, String> {
        let resolved_parent = validated_directory(parent)?;
        let temporary = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in(parent)
            .map_err(|error| error.to_string())?;
        // Disarm silent Drop cleanup. Deletion happens only after the checks in
        // close(); a failed proof retains the exact newly-created path for recovery.
        let path = temporary.keep();
        let proof = (|| {
            let resolved = validated_directory(&path)?;
            if resolved.parent() != Some(resolved_parent.as_path()) {
                return Err("New fixture directory escaped its exact parent".to_string());
            }
            let identity =
                hangar_fs::validate_local_content_path(&path).map_err(|error| error.to_string())?;
            let volume = identity
                .volume_id
                .ok_or("Missing ownership volume identity")?;
            let inode = identity
                .inode_key
                .ok_or("Missing ownership file identity")?;
            Ok((volume, inode))
        })();
        match proof {
            Ok((volume, inode)) => Ok(Self {
                path,
                parent: parent.to_path_buf(),
                volume,
                inode,
            }),
            Err(error) => Err(format!(
                "{error}; newly created directory retained without deletion: {}",
                path.display()
            )),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let parent = validated_directory(&self.parent)?;
        let resolved = validated_directory(&self.path)?;
        if resolved.parent() != Some(parent.as_path()) {
            return Err("Owned fixture no longer resolves inside its exact parent".into());
        }
        let identity = hangar_fs::validate_local_content_path(&self.path)
            .map_err(|error| error.to_string())?;
        if identity.volume_id.as_deref() != Some(self.volume.as_str())
            || identity.inode_key.as_deref() != Some(self.inode.as_str())
        {
            return Err(
                "Owned fixture directory identity changed; refusing cleanup or writes".into(),
            );
        }
        Ok(())
    }

    pub fn ownership_evidence(&self) -> Result<serde_json::Value, String> {
        self.validate()?;
        Ok(serde_json::json!({"path": self.path, "parent": self.parent,
            "volume": self.volume, "inode": self.inode,
            "proof": "captured-at-create-and-revalidated-in-owning-process"}))
    }

    pub fn ensure_parent(&self, destination: &Path) -> Result<(), String> {
        self.validate()?;
        let parent = destination
            .parent()
            .ok_or("Missing generated file parent")?;
        let relative = parent
            .strip_prefix(&self.path)
            .map_err(|_| "Generated file is outside its owned root")?;
        let mut current = self.path.clone();
        let resolved_root = validated_directory(&self.path)?;
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err("Non-local generated path component".into());
            };
            current.push(name);
            match fs::create_dir(&current) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.to_string()),
            }
            let resolved = validated_directory(&current)?;
            if !resolved.starts_with(&resolved_root) {
                return Err("Generated parent escaped the owned root".into());
            }
        }
        self.validate()
    }

    pub fn close(self) -> Result<(), String> {
        let failure = |error| {
            format!(
                "{error}; retained synthetic directory: {}",
                self.path.display()
            )
        };
        self.validate().map_err(&failure)?;
        fs::remove_dir_all(&self.path).map_err(|error| failure(error.to_string()))?;
        match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(failure(format!("Could not verify cleanup: {error}"))),
            Ok(_) => Err(failure(
                "Synthetic directory still exists after cleanup".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_directory_cleanup_preserves_preexisting_sibling() {
        let parent = tempfile::tempdir().unwrap();
        let existing = parent.path().join("fixtures");
        fs::create_dir(&existing).unwrap();
        let sentinel = existing.join("keep.txt");
        fs::write(&sentinel, b"preexisting").unwrap();
        let owned = OwnedDirectory::create(parent.path(), "fixtures-run-").unwrap();
        let created = owned.path.clone();
        let file = owned.path.join("nested").join("sample.md");
        owned.ensure_parent(&file).unwrap();
        fs::write(file, b"synthetic").unwrap();
        owned.close().unwrap();
        assert!(!created.exists());
        assert_eq!(fs::read(sentinel).unwrap(), b"preexisting");
    }

    #[test]
    fn failed_identity_proof_preserves_data_for_verified_owner_cleanup() {
        let parent = tempfile::tempdir().unwrap();
        let owned = OwnedDirectory::create(parent.path(), "fixtures-run-").unwrap();
        let impostor = OwnedDirectory {
            path: owned.path.clone(),
            parent: owned.parent.clone(),
            volume: owned.volume.clone(),
            inode: "not-the-created-directory".into(),
        };
        let sentinel = owned.path.join("keep.txt");
        fs::write(&sentinel, b"retained").unwrap();
        assert!(impostor.close().unwrap_err().contains("identity changed"));
        assert_eq!(fs::read(sentinel).unwrap(), b"retained");
        owned.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn existing_reparse_parent_is_rejected_before_generating_descendants() {
        use std::os::windows::fs::MetadataExt;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let parent = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let owned = OwnedDirectory::create(parent.path(), "fixtures-run-").unwrap();
        let link = owned.path.join("linked");
        // Same test-only NTFS junction pattern as hangar-fs's directory-link
        // fixtures. No symlink privilege, policy change or skipped assertion.
        let status = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("The synthetic NTFS junction fixture must be created");
        assert!(
            status.success(),
            "Synthetic junction creation failed: {status}"
        );
        assert_ne!(
            fs::symlink_metadata(&link).unwrap().file_attributes() & 0x400,
            0,
            "The fixture must be an actual Windows reparse point"
        );
        assert!(owned
            .ensure_parent(&link.join("child").join("sample.md"))
            .is_err());
        assert!(!outside.path().join("child").exists());
        // Remove only this test-created link; do not traverse its target.
        fs::remove_dir(&link).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        owned.close().unwrap();
        parent.close().unwrap();
        outside.close().unwrap();
    }
}
