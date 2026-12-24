//! What earlier readings of the What changed screen found out, so that opening it again
//! doesn't read thousands of unchanged files once more.
//!
//! It is kept in memory only, never on disk, and it is lost when Code Hangar closes, when a
//! project is removed and on Start over. An answer is used again only while Windows says the
//! file is the same one, unchanged since. A program that changes a file and also puts its change
//! time back would go unnoticed, so this serves that screen alone: a review mark, a Windows
//! question and an answer to an AI app read everything again.
use super::git_snapshot::OnDisk;
use super::*;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Projects whose tracked files are remembered; the one read longest ago leaves first.
const PROJECTS: usize = 4;
/// Room for the conversations' changes, as text; the one used longest ago leaves first.
const CONVERSATION_BYTES: usize = 64 * 1024 * 1024;
/// A file changed this recently isn't remembered: another write could leave the same times.
const SETTLED: Duration = Duration::from_secs(2);

/// What Windows says about one file. Any write changes it, also one that puts the size and the
/// write time back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    volume: u32,
    file_id: u64,
    size: u64,
    written: i64,
    changed: i64,
}

impl Stamp {
    /// `None` when the file can't be recognised again later: nothing there, a link, a drive
    /// that keeps no change time.
    #[cfg(windows)]
    pub(super) fn of(path: &Path) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        if !hangar_fs::local_metadata_probe_allowed(path) {
            return None;
        }
        let file = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            )
            .open(path)
            .ok()?;
        let handle = file.as_raw_handle();
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let mut times = FILE_BASIC_INFO::default();
        // SAFETY: `file` keeps the handle open, and each buffer is a writable structure of the
        // size stated for it.
        let known = unsafe {
            GetFileInformationByHandle(handle, &mut info) != 0
                && GetFileInformationByHandleEx(
                    handle,
                    FileBasicInfo,
                    std::ptr::from_mut(&mut times).cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                ) != 0
        };
        if !known
            || times.ChangeTime <= 0
            || times.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return None;
        }
        Some(Self {
            volume: info.dwVolumeSerialNumber,
            file_id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
            written: times.LastWriteTime,
            changed: times.ChangeTime,
        })
    }

    #[cfg(not(windows))]
    pub(super) fn of(_path: &Path) -> Option<Self> {
        None
    }

    fn settled(&self) -> bool {
        // Windows counts time in 100 ns steps from the year 1601.
        const UNIX_EPOCH_IN_WINDOWS_TIME: u128 = 116_444_736_000_000_000;
        let last = u128::try_from(self.written.max(self.changed)).unwrap_or(u128::MAX);
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|now| {
                let now = now.as_nanos() / 100 + UNIX_EPOCH_IN_WINDOWS_TIME;
                now > last.saturating_add(SETTLED.as_nanos() / 100)
            })
    }
}

struct TrackedFile {
    stamp: Stamp,
    /// Git's id the file was compared with.
    oid: String,
    answer: OnDisk,
}

struct Conversation {
    /// The conversation as it was asked for: its changes name it that way.
    asked: String,
    stamp: Stamp,
    /// The changes it recorded, secrets already hidden, as JSON: what it holds is what it
    /// takes. How the files look now isn't part of it.
    changes: Arc<str>,
}

#[derive(Default)]
struct Kept {
    /// Counts the times everything was forgotten, so a reading that began before can't put
    /// anything back.
    forgotten: u64,
    /// The one used last is last, in both lists.
    projects: Vec<(PathBuf, HashMap<String, TrackedFile>)>,
    conversations: Vec<Conversation>,
}

#[derive(Default)]
pub(crate) struct ReviewMemory(Mutex<Kept>);

impl ReviewMemory {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        let kept = self.kept();
        kept.projects.is_empty() && kept.conversations.is_empty()
    }

    pub(crate) fn forget_everything(&self) {
        let mut kept = self.kept();
        *kept = Kept {
            forgotten: kept.forgotten + 1,
            ..Kept::default()
        };
    }

    /// One reading of the project in `root` that may use what is remembered, and add to it.
    pub(super) fn reading(&self, root: &Path) -> Remembering<'_> {
        let mut kept = self.kept();
        let files = match kept.projects.iter().position(|(known, _)| known == root) {
            Some(index) => kept.projects.remove(index).1,
            None => HashMap::new(),
        };
        kept.projects.push((root.to_path_buf(), files));
        if kept.projects.len() > PROJECTS {
            kept.projects.remove(0);
        }
        Remembering {
            memory: self,
            root: root.to_path_buf(),
            forgotten: kept.forgotten,
        }
    }
}

pub(super) struct Remembering<'a> {
    memory: &'a ReviewMemory,
    root: PathBuf,
    forgotten: u64,
}

impl Remembering<'_> {
    /// `read`'s answer about the tracked file at `target`, or the one an earlier reading got for
    /// the same bytes and the same Git id.
    pub(super) fn tracked_file(
        &self,
        name: &str,
        target: &Path,
        oid: &str,
        read: impl FnOnce() -> OnDisk,
    ) -> OnDisk {
        let Some(before) = Stamp::of(target) else {
            return read();
        };
        let known = self
            .files_of(&mut self.memory.kept())
            .and_then(|files| files.get(name))
            .filter(|known| known.stamp == before && known.oid == oid)
            .map(|known| known.answer);
        if let Some(answer) = known {
            return answer;
        }
        let answer = read();
        // Compare is also the answer to any doubt, such as a file that couldn't be opened, and
        // costs little to find out again.
        let certain = matches!(answer, OnDisk::Unchanged | OnDisk::CannotShow);
        if certain && before.settled() && Stamp::of(target).as_ref() == Some(&before) {
            if let Some(files) = self.files_of(&mut self.memory.kept()) {
                files.insert(
                    name.to_string(),
                    TrackedFile {
                        stamp: before,
                        oid: oid.to_string(),
                        answer,
                    },
                );
            }
        }
        answer
    }

    fn files_of<'k>(&self, kept: &'k mut Kept) -> Option<&'k mut HashMap<String, TrackedFile>> {
        if kept.forgotten != self.forgotten {
            return None;
        }
        kept.projects
            .iter_mut()
            .find(|(root, _)| *root == self.root)
            .map(|(_, files)| files)
    }

    /// The changes `read` finds in the conversation `asked`, whose file is at `path`, or the
    /// ones an earlier reading found in the same bytes.
    pub(super) fn conversation(
        &self,
        asked: &str,
        path: &Path,
        read: impl FnOnce() -> Result<SessionChangeSet, String>,
    ) -> Result<SessionChangeSet, String> {
        let Some(before) = Stamp::of(path) else {
            return read();
        };
        if let Some(changes) = self.known_conversation(asked, &before) {
            return Ok(changes);
        }
        let found = read()?;
        if before.settled() && Stamp::of(path).as_ref() == Some(&before) {
            if let Ok(changes) = serde_json::to_string(&found) {
                self.keep_conversation(Conversation {
                    asked: asked.to_string(),
                    stamp: before,
                    changes: changes.into(),
                });
            }
        }
        Ok(found)
    }

    fn known_conversation(&self, asked: &str, stamp: &Stamp) -> Option<SessionChangeSet> {
        let changes = {
            let conversations = &mut self.memory.kept().conversations;
            let index = conversations
                .iter()
                .position(|known| known.asked == asked && known.stamp == *stamp)?;
            conversations[index..].rotate_left(1);
            conversations.last()?.changes.clone()
        };
        serde_json::from_str(&changes).ok()
    }

    fn keep_conversation(&self, conversation: Conversation) {
        let mut kept = self.memory.kept();
        if kept.forgotten != self.forgotten {
            return;
        }
        let conversations = &mut kept.conversations;
        conversations.retain(|known| known.asked != conversation.asked);
        conversations.push(conversation);
        let mut bytes = conversations
            .iter()
            .map(|known| known.changes.len())
            .sum::<usize>();
        while bytes > CONVERSATION_BYTES {
            bytes -= conversations.remove(0).changes.len();
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A file whose last change is old enough to be remembered.
    fn settle(path: &Path) {
        while !Stamp::of(path).unwrap().settled() {
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn write_keeping_the_time(path: &Path, text: &str) {
        let written = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(written).unwrap();
    }

    /// Asks for a tracked file and says whether its bytes were read again.
    fn read_again(earlier: &Remembering<'_>, path: &Path, oid: &str) -> bool {
        let mut read = false;
        earlier.tracked_file("a.txt", path, oid, || {
            read = true;
            OnDisk::Unchanged
        });
        read
    }

    #[test]
    fn a_tracked_file_is_read_again_only_when_something_changed() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        fs::write(&file, "one").unwrap();
        let memory = ReviewMemory::default();
        let earlier = memory.reading(root.path());
        // Changed a moment ago: not remembered.
        assert!(read_again(&earlier, &file, "id"));
        assert!(read_again(&earlier, &file, "id"));

        settle(&file);
        assert!(read_again(&earlier, &file, "id"));
        assert!(!read_again(&earlier, &file, "id"));
        assert!(!read_again(&memory.reading(root.path()), &file, "id"));
        // Another Git id asks another question.
        assert!(read_again(&earlier, &file, "other id"));
        assert!(!read_again(&earlier, &file, "other id"));
        // Same size, and the old write time put back.
        write_keeping_the_time(&file, "two");
        settle(&file);
        assert!(read_again(&earlier, &file, "other id"));
        // Another file with the same name.
        assert!(!read_again(&earlier, &file, "other id"));
        fs::rename(&file, root.path().join("b.txt")).unwrap();
        fs::write(&file, "two").unwrap();
        settle(&file);
        assert!(read_again(&earlier, &file, "other id"));
        // Another project's file of that name.
        let other = memory.reading(&root.path().join("other"));
        assert!(read_again(&other, &file, "other id"));
    }

    #[test]
    fn a_doubt_or_a_file_that_is_gone_is_never_remembered() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        fs::write(&file, "one").unwrap();
        settle(&file);
        let memory = ReviewMemory::default();
        let earlier = memory.reading(root.path());
        for _ in 0..2 {
            let answer = earlier.tracked_file("a.txt", &file, "id", || OnDisk::Compare);
            assert_eq!(answer, OnDisk::Compare);
        }
        assert!(read_again(&earlier, &file, "id"));
        // Written while it was being read.
        let changing = root.path().join("c.txt");
        fs::write(&changing, "one").unwrap();
        settle(&changing);
        earlier.tracked_file("c.txt", &changing, "id", || {
            fs::write(&changing, "two").unwrap();
            OnDisk::Unchanged
        });
        let kept = memory.kept();
        assert!(!kept.projects[0].1.contains_key("c.txt"));
        drop(kept);
        assert!(read_again(&earlier, &root.path().join("gone.txt"), "id"));
        assert!(read_again(&earlier, &root.path().join("gone.txt"), "id"));
    }

    fn changes(note: &str) -> SessionChangeSet {
        let mut set = crate::session_changes::unsupported_change_set("chat.jsonl".to_string());
        set.coverage.note = note.to_string();
        set
    }

    #[test]
    fn a_conversation_is_read_again_only_when_its_file_changed() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("chat.jsonl");
        fs::write(&file, "one").unwrap();
        settle(&file);
        let memory = ReviewMemory::default();
        let earlier = memory.reading(root.path());
        let ask = |asked: &str, now: &str| {
            earlier
                .conversation(asked, &file, || Ok(changes(now)))
                .unwrap()
        };
        assert_eq!(ask("chat.jsonl", "first"), changes("first"));
        assert_eq!(ask("chat.jsonl", "second"), changes("first"));
        // Asked for by another name, its changes name it that way.
        assert_eq!(ask("CHAT.jsonl", "third"), changes("third"));
        write_keeping_the_time(&file, "two");
        assert_eq!(ask("chat.jsonl", "fourth"), changes("fourth"));
        assert!(earlier
            .conversation("chat.jsonl", &file, || Err("unreadable".to_string()))
            .is_err());
    }

    #[test]
    fn it_holds_a_few_projects_and_a_bounded_amount_of_text() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        fs::write(&file, "one").unwrap();
        settle(&file);
        let memory = ReviewMemory::default();
        let project = |index: usize| root.path().join(format!("project{index}"));
        for index in 0..PROJECTS {
            assert!(read_again(&memory.reading(&project(index)), &file, "id"));
        }
        // The first is used again, so the second is the one that leaves.
        assert!(!read_again(&memory.reading(&project(0)), &file, "id"));
        assert!(read_again(&memory.reading(&project(PROJECTS)), &file, "id"));
        assert!(!read_again(&memory.reading(&project(0)), &file, "id"));
        assert!(read_again(&memory.reading(&project(1)), &file, "id"));

        let earlier = memory.reading(root.path());
        let long = "x".repeat(CONVERSATION_BYTES / 3);
        for asked in ["one", "two", "one", "three"] {
            earlier
                .conversation(asked, &file, || Ok(changes(&long)))
                .unwrap();
        }
        let held = |memory: &ReviewMemory| {
            let kept = memory.kept();
            let held = kept.conversations.iter().map(|known| known.asked.clone());
            held.collect::<Vec<_>>()
        };
        assert_eq!(held(&memory), ["one", "three"]);
        // One that is too long on its own isn't kept.
        earlier
            .conversation("four", &file, || {
                Ok(changes(&"x".repeat(CONVERSATION_BYTES + 1)))
            })
            .unwrap();
        assert!(!held(&memory).contains(&"four".to_string()));
    }

    #[test]
    fn a_reading_that_began_before_forgetting_puts_nothing_back() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        fs::write(&file, "one").unwrap();
        settle(&file);
        let memory = ReviewMemory::default();
        let earlier = memory.reading(root.path());
        let ask = |note: &str| {
            earlier
                .conversation("chat", &file, || Ok(changes(note)))
                .unwrap()
        };
        assert!(read_again(&earlier, &file, "id"));
        ask("first");
        memory.forget_everything();
        for _ in 0..2 {
            assert!(read_again(&earlier, &file, "id"));
        }
        ask("second");
        assert_eq!(ask("third"), changes("third"));
        assert!(memory.is_empty());
    }
}
