//! Which recorded paths are inside one project, for one reading of it.
//!
//! [`authorized_change_path`] proves every folder above a file for each file. One reading asks
//! about the same few folders thousands of times, so each folder's answer is kept until that
//! reading ends. The file itself is asked about every time, and reading its bytes still goes
//! through `open_local_file_no_recall`, which proves the whole path again: a folder that a
//! link replaces in the middle of a reading gives no bytes.
use super::*;
use crate::DirectLocalObjectIdentity;
use hangar_core::FileIdentity;
use std::sync::Mutex;

#[derive(Clone, Copy)]
struct Folder {
    /// Every folder from the drive down to this one is a plain folder on this PC.
    plain: bool,
    /// The project folder is this one or one above it.
    inside: bool,
}

pub(super) struct ProjectPaths {
    root: PathBuf,
    /// `None` when the project folder isn't a plain folder on this PC: nothing is inside then.
    root_identity: Option<DirectLocalObjectIdentity>,
    folders: Mutex<HashMap<PathBuf, Folder>>,
}

impl ProjectPaths {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            root_identity: crate::direct_local_object_identity(root)
                .filter(|identity| identity.directory),
            folders: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    fn folder(&self, folder: &Path, root: &DirectLocalObjectIdentity) -> Folder {
        let known = self.folders.lock().ok();
        if let Some(known) = known.and_then(|folders| folders.get(folder).copied()) {
            return known;
        }
        let above = folder.parent().map_or(
            Folder {
                plain: true,
                inside: false,
            },
            |parent| self.folder(parent, root),
        );
        let answer = if above.plain {
            let identity = hangar_fs::inspect_path_identity(folder);
            Folder {
                plain: hangar_fs::identity_allows_local_content(&identity),
                inside: above.inside || root.is_at(folder, &identity),
            }
        } else {
            above
        };
        if let Ok(mut folders) = self.folders.lock() {
            folders.insert(folder.to_path_buf(), answer);
        }
        answer
    }

    /// The answer of [`authorized_change_path`], with what Windows says about the entry itself
    /// (`None` when nothing is there).
    pub(super) fn check(&self, recorded: &str) -> Option<(PathBuf, Option<FileIdentity>)> {
        let root = self.root_identity.as_ref()?;
        let path = recorded_path_in(&self.root, recorded)?;
        // The two paths this can't answer folder by folder: a drive on its own, and one deeper
        // than the ordinary check goes.
        let Some(parent) = path
            .parent()
            .filter(|_| path.ancestors().count() <= MAX_FOLDERS)
        else {
            let path = authorized_change_path(&self.root, recorded)?;
            let identity = entry_identity(&path);
            return Some((path, identity));
        };
        if !hangar_fs::local_metadata_probe_allowed(&path) {
            return None;
        }
        let above = self.folder(parent, root);
        if !above.plain {
            return None;
        }
        let identity = entry_identity(&path);
        let inside = above.inside
            || identity
                .as_ref()
                .is_some_and(|identity| root.is_at(&path, identity));
        let plain = identity.as_ref().is_none_or(is_plain_entry);
        (inside && plain).then_some((path, identity))
    }

    pub(super) fn authorized(&self, recorded: &str) -> Option<PathBuf> {
        self.check(recorded).map(|(path, _)| path)
    }
}

const MAX_FOLDERS: usize = 256;

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn link(at: &Path, to: &Path) {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .output()
            .unwrap();
        assert!(made.status.success());
    }

    /// Every spelling gets the answer of the ordinary check, asked twice so the kept folders
    /// answer too.
    #[test]
    fn kept_folders_answer_as_the_ordinary_check_does() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Project");
        let outside = temp.path().join("outside");
        fs::create_dir_all(root.join("src").join("deep")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("src").join("a.txt"), "a").unwrap();
        fs::write(outside.join("b.txt"), "b").unwrap();
        link(&root.join("leads-out"), &outside);
        link(&temp.path().join("leads-in"), &root);
        let full = |path: &Path| path.to_string_lossy().into_owned();
        let in_root = |rest: &str| full(&root.join(rest));
        let deep = "d/".repeat(300) + "x.txt";
        let mut inside = 0;
        let spellings = [
            String::new(),
            ".".into(),
            "src".into(),
            "src/a.txt".into(),
            r"src\a.txt".into(),
            "SRC/A.TXT".into(),
            "./src/./a.txt".into(),
            "src/gone.txt".into(),
            "gone/gone.txt".into(),
            "src/a.txt/below-a-file.txt".into(),
            "src/a.txt:stream".into(),
            "src/what?.txt".into(),
            "src/../src/a.txt".into(),
            "../outside/b.txt".into(),
            "leads-out".into(),
            "leads-out/b.txt".into(),
            deep.clone(),
            in_root(&deep),
            full(&root),
            in_root("src/a.txt"),
            in_root("src/a.txt").replace('\\', "/"),
            in_root("src/a.txt").to_uppercase(),
            format!(r"\\?\{}", in_root(r"src\a.txt")),
            in_root("../outside/b.txt"),
            in_root("leads-out/b.txt"),
            full(&outside.join("b.txt")),
            full(&temp.path().join("leads-in").join("src").join("a.txt")),
            full(temp.path()),
            r"C:\".into(),
            "C:relative.txt".into(),
            r"\rooted.txt".into(),
            r"\\server.invalid\share\a.txt".into(),
        ];
        let paths = ProjectPaths::new(&root);
        for recorded in spellings.iter().chain(&spellings) {
            let ordinary = authorized_change_path(&root, recorded);
            inside += usize::from(ordinary.is_some());
            let checked = paths.check(recorded);
            assert_eq!(
                checked.as_ref().map(|(path, _)| path),
                ordinary.as_ref(),
                "{recorded}"
            );
            if let Some((path, identity)) = checked {
                assert_eq!(
                    identity.is_some(),
                    fs::symlink_metadata(&path).is_ok(),
                    "{recorded}"
                );
            }
        }
        assert!(inside > 20, "the table has paths inside the project");
        // A project folder that isn't there, or is a link, has nothing inside.
        for root in [temp.path().join("gone"), temp.path().join("leads-in")] {
            assert!(ProjectPaths::new(&root).check("src/a.txt").is_none());
            assert!(authorized_change_path(&root, "src/a.txt").is_none());
        }
    }

    /// A folder is asked about once per reading.
    #[test]
    fn one_reading_keeps_each_folder() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("src").join("deep")).unwrap();
        let paths = ProjectPaths::new(root.path());
        for index in 0..50 {
            assert!(paths.check(&format!("src/deep/{index}.txt")).is_some());
        }
        let kept = paths.folders.lock().unwrap().len();
        assert_eq!(
            kept,
            root.path().join("src").join("deep").ancestors().count()
        );
    }

    /// The kept answer of a folder outlives the folder, so what is read must not: a link put in
    /// its place in the middle of a reading gives no bytes, and the next reading sees it.
    #[test]
    fn a_link_made_in_the_middle_of_a_reading_gives_no_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let outside = temp.path().join("outside");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("sub").join("a.txt"), "inside\n").unwrap();
        fs::write(outside.join("a.txt"), "new\n").unwrap();
        let paths = ProjectPaths::new(&root);
        assert!(paths.check("sub/a.txt").is_some());

        fs::rename(root.join("sub"), temp.path().join("moved")).unwrap();
        link(&root.join("sub"), &outside);

        let mut change = super::super::tests::change("sub/a.txt");
        let seen = compare_file_change(&paths, &mut change);
        assert_eq!(
            seen.status, "unverified",
            "nothing was read through the link"
        );
        assert!(git_snapshot::reads_no_bytes(&paths, "sub/a.txt"));
        assert!(ProjectPaths::new(&root).check("sub/a.txt").is_none());
    }
}
