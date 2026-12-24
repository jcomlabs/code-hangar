//! Bounded object reads only: Git never compares or converts working-tree files.
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const FILE_CAP: usize = 128;
/// Working-tree files checked against the index by their Git blob id before any is read
/// through Git. A file whose id matches is unchanged and costs no Git process.
const UNCHANGED_CHECK_CAP: usize = 5_000;
const TEXT_CAP: u64 = 192 * 1024;
type Entries = BTreeMap<String, String>;

/// What a reading left out, by reason: each is said in its own words, so a file with a private
/// name never reads as "too many changes".
#[derive(Default)]
struct Incomplete {
    /// More than is read at once, out of time, or an answer from Git that isn't understood.
    limit: bool,
    private: BTreeSet<String>,
    odd_names: BTreeSet<String>,
    links: BTreeSet<String>,
    submodules: BTreeSet<String>,
    conflicts: BTreeSet<String>,
    not_text: BTreeSet<String>,
}

impl Incomplete {
    /// Counts a path [`allowed_path`] refuses.
    fn refused_name(&mut self, path: &str) {
        if private_name(path) {
            self.private.insert(path.to_owned());
        } else {
            self.odd_names.insert(path.to_owned());
        }
    }

    /// The files that were never compared: how many and why. Empty when there are none.
    fn never_compared(&self) -> String {
        let mut said = String::new();
        for (files, one, many) in [
            (
                &self.private,
                "its name is private or protected",
                "their names are private or protected",
            ),
            (
                &self.odd_names,
                "its name has characters Code Hangar doesn't accept",
                "their names have characters Code Hangar doesn't accept",
            ),
        ] {
            let _ = match files.len() {
                0 => Ok(()),
                1 => write!(said, " Never compared, because {one}: 1 file."),
                count => write!(said, " Never compared, because {many}: {count} files."),
            };
        }
        let kinds: Vec<String> = [
            (&self.links, "symbolic link", "symbolic links"),
            (&self.submodules, "submodule", "submodules"),
            (
                &self.conflicts,
                "file with a merge conflict",
                "files with merge conflicts",
            ),
            (
                &self.not_text,
                "file that is binary, very large or unreadable",
                "files that are binary, very large or unreadable",
            ),
        ]
        .into_iter()
        .filter(|(files, ..)| !files.is_empty())
        .map(|(files, one, many)| {
            let count = files.len();
            format!("{count} {}", if count == 1 { one } else { many })
        })
        .collect();
        if !kinds.is_empty() {
            let _ = write!(said, " Not compared: {}.", kinds.join(", "));
        }
        said
    }
}

pub(super) fn read(
    paths: &ProjectPaths,
    reviewed_head: Option<&str>,
    now: impl Fn() -> Instant + Sync,
    earlier: Option<&Remembering<'_>>,
) -> Result<SessionChangeSet, String> {
    let root = paths.root();
    let deadline = now() + GIT_TIMEOUT;
    let deadline_reached = || now() >= deadline;
    let mut incomplete = Incomplete::default();
    let timing = std::env::var_os("CODEHANGAR_TIMING").is_some();
    let started = Instant::now();
    let blobs = std::cell::Cell::new(0usize);
    let lap = |what: &str| {
        if timing {
            eprintln!(
                "recap:   git {what} after {:?} ({} objects read)",
                started.elapsed(),
                blobs.get()
            );
        }
    };
    // One prepared Git for the whole read (see GitSession).
    let git = git_session(root)?;
    lap("session");
    let index = entries(&git, root, None, &mut incomplete)?;
    lap("index");
    let head = read_git_head_in(&git, root);
    // Blobs a comparison is about to read come from one `cat-file --batch` read (a Git
    // process per blob is slow); any blob not read that way is read
    // on its own, as before.
    let fetched = std::cell::RefCell::new(HashMap::<String, Result<String, String>>::new());
    let prefetch = |oids: &[&String]| {
        let missing: Vec<&String> = oids
            .iter()
            .copied()
            .filter(|oid| !fetched.borrow().contains_key(*oid))
            .collect();
        let got = blobs_at_once(&git, root, &missing);
        fetched.borrow_mut().extend(got);
    };
    let read_blob = |oid: Option<&String>| {
        blobs.set(blobs.get() + usize::from(oid.is_some()));
        if let Some(found) = oid.and_then(|oid| fetched.borrow().get(oid).cloned()) {
            return found;
        }
        blob(&git, root, oid)
    };
    // Each comparison reads what it needs; nothing it read is kept for the next one.
    let forget = || fetched.borrow_mut().clear();
    let blob_reader = Blobs {
        read: &read_blob,
        prefetch: &prefetch,
        done: &forget,
    };
    let mut committed_now = match head.as_deref() {
        Some(oid) => entries(&git, root, Some(oid), &mut incomplete)?,
        None => Entries::new(),
    };
    lap("head");
    let requested = reviewed_head.is_some();
    let mut unavailable = false;
    let committed = match reviewed_head.filter(|oid| valid_git_oid(oid)) {
        Some(oid) => match entries(&git, root, Some(oid), &mut incomplete) {
            Ok(previous) => compare(
                &blob_reader,
                None,
                &previous,
                &committed_now,
                deadline_reached,
                &mut incomplete,
            ),
            Err(_) => {
                unavailable = true;
                String::new()
            }
        },
        None => {
            unavailable = requested;
            String::new()
        }
    };
    lap("since review");
    // A file with a merge conflict isn't in `index`: beside the last commit it would read as
    // deleted.
    committed_now.retain(|path, _| !incomplete.conflicts.contains(path));
    let staged = compare(
        &blob_reader,
        None,
        &committed_now,
        &index,
        deadline_reached,
        &mut incomplete,
    );
    lap("staged");
    // The check on disk must leave time to compare the files it finds changed: one that used up
    // all of it would show none of them. It gets five eighths of what is left (5 of the 8
    // seconds when Git answered at once).
    let started = now();
    let check_ends = started + deadline.saturating_duration_since(started) * 5 / 8;
    let working = compare(
        &blob_reader,
        Some(&DiskCheck {
            project: paths,
            out_of_time: &|| now() >= check_ends,
            earlier,
        }),
        &index,
        &index,
        deadline_reached,
        &mut incomplete,
    );
    lap("working");
    // ls-files enumerates paths; unlike status, it does not refresh/convert file content.
    let untracked = run_git_in(
        &git,
        root,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    incomplete.limit |= untracked.truncated;
    lap("untracked");
    let mut untracked_paths = Vec::new();
    for path in untracked.text.split('\0').filter(|path| !path.is_empty()) {
        if !allowed_path(path) {
            incomplete.refused_name(path);
        } else if untracked_paths.len() < FILE_CAP {
            untracked_paths.push(path.to_owned());
        } else {
            incomplete.limit = true;
        }
    }
    let mut result = super::super::session_changes::build_git_change_set(
        format!("git:{}", root.to_string_lossy()),
        super::super::session_changes::GitChangeEvidence {
            committed_patch: &committed,
            staged_patch: &staged,
            working_patch: &working,
            untracked_paths: &untracked_paths,
            output_truncated: incomplete.limit,
            never_compared: &incomplete.never_compared(),
            committed_since_requested: requested,
            committed_since_unavailable: unavailable,
        },
    );
    result.coverage.note.push_str(" Code Hangar compares the files itself and never runs Git's filters, text conversions or submodules. Private, protected, unreadable or very large files are skipped, so this list may be missing some changes, and it can differ from what Git itself shows.");
    Ok(result)
}

fn allowed_path(path: &str) -> bool {
    !path.is_empty()
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | ':' | '\\'))
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && !path
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(".git"))
        && !private_name(path)
}

fn private_name(path: &str) -> bool {
    hangar_protect::is_sensitive_path(path)
        || hangar_protect::protected_level_for_path(path).is_some()
}

fn entries(
    git: &GitSession,
    root: &Path,
    revision: Option<&str>,
    incomplete: &mut Incomplete,
) -> Result<Entries, String> {
    let output = match revision {
        Some(oid) => run_git_in(git, root, &["ls-tree", "-r", "-z", oid])?,
        None => run_git_in(git, root, &["ls-files", "--stage", "-z"])?,
    };
    incomplete.limit |= output.truncated;
    let mut result = Entries::new();
    for record in output.text.split('\0').filter(|record| !record.is_empty()) {
        let Some((metadata, path)) = record.split_once('\t') else {
            incomplete.limit = true;
            continue;
        };
        let fields = metadata.split_whitespace().collect::<Vec<_>>();
        let oid = if revision.is_some() {
            fields.get(2)
        } else {
            fields.get(1)
        };
        let Some(oid) = oid.filter(|oid| fields.len() == 3 && valid_git_oid(oid)) else {
            incomplete.limit = true;
            continue;
        };
        if !allowed_path(path) {
            incomplete.refused_name(path);
        } else if revision.is_none() && fields[2] != "0" {
            incomplete.conflicts.insert(path.to_owned());
        } else {
            match fields[0] {
                "100644" | "100755" => {
                    result.insert(path.to_owned(), (*oid).to_owned());
                }
                "120000" => {
                    incomplete.links.insert(path.to_owned());
                }
                "160000" => {
                    incomplete.submodules.insert(path.to_owned());
                }
                _ => incomplete.limit = true,
            }
        }
    }
    Ok(result)
}

fn blob(git: &GitSession, root: &Path, oid: Option<&String>) -> Result<String, String> {
    let Some(oid) = oid else {
        return Ok(String::new());
    };
    // One Git process per blob (asking its size first would be a second process).
    // The output is bounded anyway, and a blob over the cap is refused the
    // same way; missing promisor objects stay missing (GIT_NO_LAZY_FETCH).
    let output = run_git_in(git, root, &["cat-file", "blob", oid])?;
    if output.text.len() as u64 > TEXT_CAP {
        return Err("This file is too large to compare".into());
    }
    if output.truncated || output.text.contains('\0') {
        return Err("Unsupported blob".into());
    }
    Ok(output.text.replace("\r\n", "\n"))
}

/// Each of `oids` read the way [`blob`] reads one, with two Git processes for all of them:
/// `cat-file --batch-check` for their kind and size, then `cat-file --batch` for the blobs
/// small enough to compare. Only valid object ids reach Git's input. Anything that goes
/// wrong leaves the rest out of the answer, and those are then read one by one as before.
fn blobs_at_once(
    git: &GitSession,
    root: &Path,
    oids: &[&String],
) -> HashMap<String, Result<String, String>> {
    let mut answers = HashMap::new();
    let mut unique: Vec<&String> = oids
        .iter()
        .copied()
        .filter(|oid| valid_git_oid(oid))
        .collect();
    unique.sort();
    unique.dedup();
    if unique.len() < 2 {
        return answers;
    }
    let input = |ids: &[&String]| {
        ids.iter()
            .flat_map(|oid| oid.bytes().chain(std::iter::once(b'\n')))
            .collect::<Vec<u8>>()
    };
    let Ok((check, false)) = run_git_bytes_in(
        git,
        root,
        &["cat-file", "--batch-check"],
        Some(input(&unique)),
        GIT_OUTPUT_CAP,
    ) else {
        return answers;
    };
    let Ok(check) = String::from_utf8(check) else {
        return answers;
    };
    let mut small = Vec::new();
    let mut expected = 0usize;
    let lines: Vec<&str> = check.lines().collect();
    if lines.len() != unique.len() {
        return answers;
    }
    for (oid, line) in unique.iter().zip(lines) {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields.as_slice() {
            [id, "blob", size] if id == oid => match size.parse::<u64>() {
                Ok(size) if size <= TEXT_CAP => {
                    expected += size as usize + id.len() + 32;
                    small.push(*oid);
                }
                Ok(_) => {
                    answers.insert(
                        (*oid).clone(),
                        Err("This file is too large to compare".to_string()),
                    );
                }
                Err(_) => return HashMap::new(),
            },
            // Missing, or not a blob: what reading it alone would refuse too.
            [id, ..] if id == oid => {
                answers.insert((*oid).clone(), Err("Unsupported blob".to_string()));
            }
            _ => return HashMap::new(),
        }
    }
    if small.is_empty() {
        return answers;
    }
    let Ok((bytes, false)) = run_git_bytes_in(
        git,
        root,
        &["cat-file", "--batch"],
        Some(input(&small)),
        expected.saturating_add(4096),
    ) else {
        return answers;
    };
    let mut rest = bytes.as_slice();
    for oid in small {
        let Some(end) = rest.iter().position(|byte| *byte == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&rest[..end]).to_string();
        let fields: Vec<&str> = header.split(' ').collect();
        let size = match fields.as_slice() {
            [id, "blob", size] if *id == oid.as_str() => match size.parse::<usize>() {
                Ok(size) => size,
                Err(_) => break,
            },
            _ => break,
        };
        let body_start = end + 1;
        let Some(body) = rest.get(body_start..body_start + size) else {
            break;
        };
        let answer = match String::from_utf8(body.to_vec()) {
            Ok(text) if !text.contains('\0') => Ok(text.replace("\r\n", "\n")),
            _ => Err("Unsupported blob".to_string()),
        };
        answers.insert(oid.clone(), answer);
        // The body is followed by one newline.
        rest = rest.get(body_start + size + 1..).unwrap_or(&[]);
    }
    answers
}

fn disk_text(paths: &ProjectPaths, path: &str) -> Result<String, String> {
    disk_raw(paths, path).map(|text| text.replace("\r\n", "\n"))
}

/// Git's id for a blob with these bytes (SHA-1 repositories): sha1("blob <len>\0" + bytes),
/// computed by Windows itself (no extra library). `None` when Windows can't compute it.
#[cfg(windows)]
fn git_blob_id(bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA1_ALG_HANDLE};
    let mut input = format!("blob {}\0", bytes.len()).into_bytes();
    input.extend_from_slice(bytes);
    let input_len = u32::try_from(input.len()).ok()?;
    let mut digest = [0u8; 20];
    // SAFETY: the pseudo-handle needs no setup; input and output are valid buffers of the
    // stated lengths for the duration of the call, and no secret is passed.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA1_ALG_HANDLE,
            std::ptr::null(),
            0,
            input.as_ptr(),
            input_len,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    };
    (status >= 0).then(|| digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(windows))]
fn git_blob_id(_bytes: &[u8]) -> Option<String> {
    None
}

/// Largest file whose bytes are read to recognise it as unchanged (binaries, big files).
const BYTES_CHECK_CAP: u64 = 64 * 1024 * 1024;

/// What the folder says about one tracked file, before Git is asked anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnDisk {
    /// Byte-for-byte the indexed blob (allowing CRLF for LF, as the comparison does).
    Unchanged,
    /// A text file that may have changed: compare it the full way.
    Compare,
    /// A binary or very large file that changed: it can't be shown as a diff, and asking
    /// Git for its blob would only fail more slowly.
    CannotShow,
    /// The check's time was over before this file's turn.
    NotChecked,
}

/// How the tracked files are checked on disk, when the folder itself is compared.
struct DiskCheck<'a> {
    project: &'a ProjectPaths,
    /// The check's own share of the time is over: no other file is read for it.
    out_of_time: &'a (dyn Fn() -> bool + Sync),
    /// What earlier readings found, when this one may use it: the What changed screen only.
    earlier: Option<&'a Remembering<'a>>,
}

/// Any doubt (a SHA-256 repository, an unreadable or online-only file) answers Compare, so
/// the file goes the full way exactly as before.
fn on_disk(paths: &ProjectPaths, path: &str, indexed: Option<&String>) -> OnDisk {
    let Some(oid) = indexed.filter(|oid| oid.len() == 40) else {
        return OnDisk::Compare;
    };
    let Ok(bytes) = disk_bytes(paths, path) else {
        return OnDisk::Compare;
    };
    let matches = |bytes: &[u8]| git_blob_id(bytes).is_some_and(|id| id.eq_ignore_ascii_case(oid));
    if matches(&bytes) {
        return OnDisk::Unchanged;
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            // With Windows line endings in the folder (core.autocrlf), the indexed blob holds
            // LF. The full comparison ignores that difference too (it compares CRLF as LF).
            if text.contains("\r\n") && matches(text.replace("\r\n", "\n").as_bytes()) {
                OnDisk::Unchanged
            } else if text.len() as u64 <= TEXT_CAP {
                OnDisk::Compare
            } else {
                OnDisk::CannotShow
            }
        }
        _ => OnDisk::CannotShow,
    }
}

/// A file larger than this is never read on a worker thread. The eight workers
/// each hold one file (plus its LF copy for CRLF text), so at most about 8 × 2 × 8 MiB
/// is held at once; larger files, up to [`BYTES_CHECK_CAP`], are read one at a time on
/// the calling thread after the workers are done.
const PARALLEL_BYTES_CAP: u64 = 8 * 1024 * 1024;

/// Test record of which thread read which file (root and path), so tests can tell
/// a skipped check and a check kept off the workers.
#[cfg(test)]
static ON_DISK_SEEN: std::sync::Mutex<Vec<(std::path::PathBuf, String, std::thread::ThreadId)>> =
    std::sync::Mutex::new(Vec::new());

/// [`on_disk`] while there is time for it, or what an earlier reading found. Recorded in tests.
fn on_disk_checked(disk: &DiskCheck<'_>, path: &str, indexed: Option<&String>) -> OnDisk {
    if (disk.out_of_time)() {
        return OnDisk::NotChecked;
    }
    let read = || {
        #[cfg(test)]
        if let Ok(mut seen) = ON_DISK_SEEN.lock() {
            seen.push((
                disk.project.root().to_path_buf(),
                path.to_string(),
                std::thread::current().id(),
            ));
        }
        on_disk(disk.project, path, indexed)
    };
    let (Some(earlier), Some(oid)) = (disk.earlier, indexed) else {
        return read();
    };
    match disk.project.authorized(path) {
        Some(target) => earlier.tracked_file(path, &target, oid, read),
        None => read(),
    }
}

/// The file is larger than [`PARALLEL_BYTES_CAP`]: a worker leaves it to the calling
/// thread. Read from the folder's own record; any doubt leaves it to the workers, whose
/// read is still bounded by [`BYTES_CHECK_CAP`].
fn too_large_for_a_worker(paths: &ProjectPaths, path: &str) -> bool {
    paths
        .authorized(path)
        .and_then(|target| fs::symlink_metadata(target).ok())
        .is_some_and(|meta| meta.is_file() && meta.len() > PARALLEL_BYTES_CAP)
}

/// [`on_disk`] for each of `paths`, in order, worked out on up to eight threads. Files
/// over [`PARALLEL_BYTES_CAP`] are checked one at a time on this thread afterwards.
fn on_disk_all(disk: &DiskCheck<'_>, before: &Entries, paths: &[&String]) -> Vec<OnDisk> {
    const THREADS: usize = 8;
    let check = |path: &str| on_disk_checked(disk, path, before.get(path));
    if paths.len() < 2 * THREADS {
        return paths.iter().map(|path| check(path)).collect();
    }
    map_in_order(paths, THREADS, |path| {
        ((disk.out_of_time)() || !too_large_for_a_worker(disk.project, path)).then(|| check(path))
    })
    .into_iter()
    .zip(paths)
    .map(|(answer, path)| match answer {
        Some(Some(answer)) => answer,
        Some(None) => check(path),
        // A check that panicked: the file goes the full way, as any doubt does.
        None => OnDisk::Compare,
    })
    .collect()
}

/// The file's bytes, read the same no-recall way as `disk_text`, for files up to
/// `BYTES_CHECK_CAP`. A link, folder, missing or online-only file is an error.
fn disk_bytes(paths: &ProjectPaths, path: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let target = paths
        .authorized(path)
        .ok_or("This path is outside the project folder")?;
    let meta = fs::symlink_metadata(&target).map_err(|error| error.to_string())?;
    if !meta.is_file() || meta.len() > BYTES_CHECK_CAP {
        return Err("Unsupported file".into());
    }
    let mut file =
        hangar_fs::open_local_file_no_recall(&target).map_err(|error| error.to_string())?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.by_ref()
        .take(BYTES_CHECK_CAP + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > BYTES_CHECK_CAP {
        return Err("Unsupported file".into());
    }
    Ok(bytes)
}

/// The file's text exactly as it is on disk (no line-ending change), read the same
/// no-recall way the comparison reads it.
fn disk_raw(paths: &ProjectPaths, path: &str) -> Result<String, String> {
    let target = paths
        .authorized(path)
        .ok_or("This path is outside the project folder")?;
    match fs::symlink_metadata(&target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.to_string()),
        Ok(meta) if !meta.is_file() || meta.len() > TEXT_CAP => Err("Unsupported file".into()),
        Ok(_) => {
            let text = hangar_fs::read_local_text_no_recall(&target, TEXT_CAP)
                .map_err(|e| e.to_string())?;
            if text.contains('\0') {
                return Err("Binary content".into());
            }
            Ok(text)
        }
    }
}

/// How a comparison reads blobs: one at a time, and many at once before it starts.
/// `done` is called once the comparison is over, so the blobs it read aren't kept.
struct Blobs<'a> {
    read: &'a dyn Fn(Option<&String>) -> Result<String, String>,
    prefetch: &'a dyn Fn(&[&String]),
    done: &'a dyn Fn(),
}

/// `working` compares `before` with the folder; without it, `before` is compared with `after`.
fn compare(
    blobs: &Blobs<'_>,
    working: Option<&DiskCheck<'_>>,
    before: &Entries,
    after: &Entries,
    deadline_reached: impl Fn() -> bool,
    incomplete: &mut Incomplete,
) -> String {
    let patch = compare_files(blobs, working, before, after, deadline_reached, incomplete);
    (blobs.done)();
    patch
}

fn compare_files(
    blobs: &Blobs<'_>,
    working: Option<&DiskCheck<'_>>,
    before: &Entries,
    after: &Entries,
    deadline_reached: impl Fn() -> bool,
    incomplete: &mut Incomplete,
) -> String {
    let mut patch = String::new();
    let paths = before.keys().chain(after.keys()).collect::<BTreeSet<_>>();
    // Once the What changed deadline has passed, nothing more is read: no files
    // checked on disk, no blobs read at once. Whatever this comparison would have looked
    // at is left out and the result says so. (With no file to look at, nothing is missing.)
    if deadline_reached() {
        incomplete.limit |= if working.is_some() {
            !paths.is_empty()
        } else {
            paths
                .iter()
                .any(|path| before.get(*path) != after.get(*path))
        };
        return patch;
    }
    // The files checked by their blob id are read and hashed on several threads at once
    // (one by one, a large repository's check would take long); the loop below
    // takes the answers in the same order as before.
    let on_disk_answers = if let Some(disk) = working {
        on_disk_all(
            disk,
            before,
            &paths
                .iter()
                .copied()
                .take(UNCHANGED_CHECK_CAP)
                .collect::<Vec<_>>(),
        )
    } else {
        Vec::new()
    };
    // The check on disk may have used up the time: then no blob is read at once either.
    if deadline_reached() {
        let comparable =
            paths
                .iter()
                .enumerate()
                .any(|(index, path)| match on_disk_answers.get(index) {
                    Some(OnDisk::Unchanged) => false,
                    Some(OnDisk::CannotShow | OnDisk::Compare | OnDisk::NotChecked) => true,
                    None => working.is_some() || before.get(*path) != after.get(*path),
                });
        incomplete.limit |= comparable;
        return patch;
    }
    // The blobs of the files the loop below will compare (the first FILE_CAP), read in one go.
    let mut wanted = Vec::new();
    let mut to_compare = 0;
    for (index, path) in paths.iter().enumerate() {
        if to_compare >= FILE_CAP {
            break;
        }
        if working.is_none() && before.get(*path) == after.get(*path) {
            continue;
        }
        if working.is_some()
            && on_disk_answers
                .get(index)
                .is_some_and(|answer| *answer != OnDisk::Compare)
        {
            continue;
        }
        to_compare += 1;
        wanted.extend(before.get(*path));
        if working.is_none() {
            wanted.extend(after.get(*path));
        }
    }
    (blobs.prefetch)(&wanted);
    let mut on_disk_answers = on_disk_answers.into_iter();
    let mut inspected = 0;
    let mut checked_unchanged = 0;
    for path in paths {
        if working.is_none() && before.get(path) == after.get(path) {
            continue;
        }
        // Most tracked files didn't change: tell that from the blob id, without Git.
        if let Some(disk) = working.filter(|_| checked_unchanged < UNCHANGED_CHECK_CAP) {
            checked_unchanged += 1;
            let answer = on_disk_answers
                .next()
                .unwrap_or_else(|| on_disk_checked(disk, path, before.get(path)));
            match answer {
                OnDisk::Unchanged => continue,
                OnDisk::CannotShow => {
                    incomplete.not_text.insert(path.clone());
                    continue;
                }
                OnDisk::NotChecked => {
                    incomplete.limit = true;
                    continue;
                }
                OnDisk::Compare => {}
            }
        }
        if inspected >= FILE_CAP || deadline_reached() || patch.len() >= GIT_OUTPUT_CAP {
            incomplete.limit = true;
            break;
        }
        inspected += 1;
        let previous = (blobs.read)(before.get(path));
        let current = if let Some(disk) = working {
            disk_text(disk.project, path)
        } else {
            (blobs.read)(after.get(path))
        };
        let (Ok(previous), Ok(current)) = (previous, current) else {
            incomplete.not_text.insert(path.clone());
            continue;
        };
        if previous == current {
            continue;
        }
        let diff = super::super::text_diff::build_diff(&previous, &current);
        incomplete.limit |= diff.truncated || diff.added_lines + diff.removed_lines > 4000;
        let mut file_patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
        for hunk in diff.hunks {
            if hunk.old_start.is_none() {
                incomplete.limit = true;
                continue;
            }
            let _ = writeln!(file_patch, "{}", hunk.header);
            for line in hunk.lines {
                let prefix = match line.kind.as_str() {
                    "added" => '+',
                    "removed" => '-',
                    "context" => ' ',
                    _ => {
                        incomplete.limit = true;
                        continue;
                    }
                };
                let _ = writeln!(file_patch, "{prefix}{}", line.content);
            }
        }
        if patch.len() + file_patch.len() > GIT_OUTPUT_CAP {
            incomplete.limit = true;
            break;
        }
        patch.push_str(&file_patch);
    }
    patch
}

/// No bytes of this file reach a reading.
#[cfg(all(test, windows))]
pub(super) fn reads_no_bytes(paths: &ProjectPaths, path: &str) -> bool {
    disk_bytes(paths, path).is_err() && disk_raw(paths, path).is_err()
}

#[cfg(test)]
pub(super) mod deadline_tests {
    use super::*;

    fn with_time(project: &ProjectPaths) -> DiskCheck<'_> {
        DiskCheck {
            project,
            out_of_time: &|| false,
            earlier: None,
        }
    }

    // Known ids from `git hash-object`: an empty file and "hello\n".
    #[cfg(windows)]
    #[test]
    fn blob_ids_match_what_git_computes() {
        assert_eq!(
            git_blob_id(b"").as_deref(),
            Some("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391")
        );
        assert_eq!(
            git_blob_id(b"hello\n").as_deref(),
            Some("ce013625030ba8dba906f756967f9e9ca394464a")
        );
    }

    /// The files checked on several threads get exactly the answers the one-by-one
    /// check gives, in the same order.
    #[cfg(windows)]
    #[test]
    fn checking_files_on_several_threads_gives_the_same_answers_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut before = Entries::new();
        for index in 0..60 {
            let name = format!("f{index:02}.txt");
            let text = format!("line {index}\n");
            std::fs::write(root.join(&name), &text).unwrap();
            let oid = match index % 4 {
                // unchanged, changed, binary changed, missing on disk
                0 => git_blob_id(text.as_bytes()).unwrap(),
                1 => git_blob_id(b"other\n").unwrap(),
                2 => {
                    std::fs::write(root.join(&name), b"\0\x01binary").unwrap();
                    git_blob_id(b"x").unwrap()
                }
                _ => {
                    std::fs::remove_file(root.join(&name)).unwrap();
                    git_blob_id(b"gone").unwrap()
                }
            };
            before.insert(name, oid);
        }
        let project = ProjectPaths::new(&root);
        let paths: Vec<&String> = before.keys().collect();
        let one_by_one: Vec<OnDisk> = paths
            .iter()
            .map(|path| on_disk(&project, path, before.get(*path)))
            .collect();
        assert!(one_by_one.contains(&OnDisk::Unchanged));
        assert!(one_by_one.contains(&OnDisk::Compare));
        assert!(one_by_one.contains(&OnDisk::CannotShow));
        assert_eq!(
            on_disk_all(&with_time(&project), &before, &paths),
            one_by_one
        );
    }

    /// Reading many blobs with two Git processes gives exactly what reading each one
    /// alone gives: text with LF endings, a refusal for a binary, an over-size or a
    /// missing object.
    #[test]
    fn reading_blobs_at_once_gives_what_reading_each_gives() {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(root.path())
                .args(args)
                .output()
                .unwrap();
            assert!(status.status.success(), "git {args:?}");
            String::from_utf8(status.stdout).unwrap()
        };
        git(&["init", "--quiet"]);
        git(&["config", "user.name", "Code Hangar Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "core.autocrlf", "false"]);
        let files: [(&str, Vec<u8>); 5] = [
            ("a.md", b"one\ntwo\n".to_vec()),
            ("b.md", b"windows\r\nendings\r\n".to_vec()),
            ("c.bin", vec![0x89, b'P', 0, 1, 2]),
            ("d.txt", "x".repeat(TEXT_CAP as usize + 10).into_bytes()),
            ("e.md", "accents: été\n".as_bytes().to_vec()),
        ];
        for (name, bytes) in &files {
            std::fs::write(root.path().join(name), bytes).unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "fixture"]);
        let mut oids: Vec<String> = git(&["ls-files", "--stage"])
            .lines()
            .map(|line| line.split_whitespace().nth(1).unwrap().to_string())
            .collect();
        // A well-formed id of no object in this repository.
        oids.push("0123456789abcdef0123456789abcdef01234567".to_string());
        let session = git_session(root.path()).unwrap();
        let refs: Vec<&String> = oids.iter().collect();
        let together = blobs_at_once(&session, root.path(), &refs);
        assert_eq!(together.len(), oids.len());
        for oid in &oids {
            let alone = blob(&session, root.path(), Some(oid));
            assert_eq!(together[oid].is_ok(), alone.is_ok(), "{oid}");
            if let Ok(text) = alone {
                assert_eq!(together[oid].as_ref().unwrap(), &text, "{oid}");
            }
        }
        assert_eq!(together.values().filter(|answer| answer.is_ok()).count(), 3);
    }

    #[test]
    fn elapsed_deadline_marks_snapshot_incomplete_before_reading_a_blob() {
        let mut before = Entries::new();
        before.insert("readme.md".into(), "a".repeat(40));
        let mut incomplete = Incomplete::default();
        let patch = compare(
            &Blobs {
                read: &|_| panic!("no blob is read once the deadline passed"),
                prefetch: &|_| {},
                done: &|| {},
            },
            None,
            &before,
            &Entries::new(),
            || true,
            &mut incomplete,
        );
        assert!(incomplete.limit);
        assert!(patch.is_empty());
    }

    pub(in super::super) fn seen_under(root: &Path) -> Vec<(String, std::thread::ThreadId)> {
        ON_DISK_SEEN
            .lock()
            .unwrap()
            .iter()
            .filter(|(seen_root, _, _)| seen_root == root)
            .map(|(_, path, thread)| (path.clone(), *thread))
            .collect()
    }

    /// Once the deadline has passed, a comparison reads no blob at once and checks
    /// no file on disk; it only says the result is incomplete. That holds when the
    /// deadline passed before it started, and when the check on disk used up the time.
    #[test]
    fn an_elapsed_deadline_reads_nothing_at_once_and_checks_no_file_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut index = Entries::new();
        for number in 0..40 {
            let name = format!("f{number:02}.md");
            std::fs::write(root.join(&name), format!("line {number}\n")).unwrap();
            index.insert(name, "b".repeat(40));
        }
        let mut changed = index.clone();
        changed.insert("f00.md".into(), "c".repeat(40));
        let project = ProjectPaths::new(&root);
        let disk = with_time(&project);
        let calls = std::cell::Cell::new(0usize);
        let blobs = Blobs {
            read: &|_| panic!("no blob is read once the deadline passed"),
            prefetch: &|_| panic!("no blobs are read at once once the deadline passed"),
            done: &|| calls.set(calls.get() + 1),
        };

        // Since review / staged: the deadline passed before the comparison started.
        let mut incomplete = Incomplete::default();
        let patch = compare(&blobs, None, &index, &changed, || true, &mut incomplete);
        assert!(incomplete.limit && patch.is_empty());
        // Nothing differs: nothing is missing.
        let mut incomplete = Incomplete::default();
        compare(&blobs, None, &index, &index, || true, &mut incomplete);
        assert!(!incomplete.limit && incomplete.never_compared().is_empty());

        // Working files: no check on disk at all.
        let mut incomplete = Incomplete::default();
        let patch = compare(
            &blobs,
            Some(&disk),
            &index,
            &index,
            || true,
            &mut incomplete,
        );
        assert!(incomplete.limit && patch.is_empty());
        assert!(seen_under(&root).is_empty(), "no file was checked on disk");

        // The check on disk used up the time: no blob is read at once after it.
        let asked = std::cell::Cell::new(0usize);
        let mut incomplete = Incomplete::default();
        let patch = compare(
            &blobs,
            Some(&disk),
            &index,
            &index,
            || {
                asked.set(asked.get() + 1);
                asked.get() > 1
            },
            &mut incomplete,
        );
        assert!(incomplete.limit && patch.is_empty());
        assert_eq!(seen_under(&root).len(), index.len());
        assert_eq!(
            calls.get(),
            4,
            "every comparison lets go of the blobs it read"
        );
    }

    /// The check on disk stops when its own share of the time is over, and what it found
    /// changed before that is still compared and shown. The rest counts as not checked.
    #[cfg(windows)]
    #[test]
    fn changes_found_before_the_check_ran_out_of_time_are_shown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let before = git_blob_id(b"before\n").unwrap();
        let mut index = Entries::new();
        for number in 0..40 {
            let name = format!("f{number:02}.md");
            std::fs::write(root.join(&name), "after\n").unwrap();
            index.insert(name, before.clone());
        }
        let project = ProjectPaths::new(&root);
        let blobs = Blobs {
            read: &|_| Ok("before\n".to_string()),
            prefetch: &|_| {},
            done: &|| {},
        };

        // Few files, checked one after the other: the time is over at the fifth one.
        let few: Entries = index.clone().into_iter().take(10).collect();
        let turns = AtomicUsize::new(0);
        let mut incomplete = Incomplete::default();
        let patch = compare(
            &blobs,
            Some(&DiskCheck {
                project: &project,
                out_of_time: &|| turns.fetch_add(1, Ordering::SeqCst) >= 4,
                earlier: None,
            }),
            &few,
            &few,
            || false,
            &mut incomplete,
        );
        assert!(
            incomplete.limit && incomplete.never_compared().is_empty(),
            "the files not checked are said to be missing, for lack of time alone"
        );
        for number in 0..10 {
            let shown = patch.contains(&format!("+++ b/f{number:02}.md\n"));
            assert_eq!(shown, number < 4, "file {number}: {patch}");
        }
        assert_eq!(seen_under(&root).len(), 4);

        // Many files, on several threads: each one in hand is finished, no other is begun.
        let paths: Vec<&String> = index.keys().collect();
        let answers = on_disk_all(
            &DiskCheck {
                project: &project,
                out_of_time: &|| seen_under(&root).len() >= 10,
                earlier: None,
            },
            &index,
            &paths,
        );
        let checked = seen_under(&root).len() - 4;
        let compared = answers.iter().filter(|a| **a == OnDisk::Compare).count();
        let left = answers.iter().filter(|a| **a == OnDisk::NotChecked).count();
        assert_eq!((compared, compared + left), (checked, index.len()));
        assert!(left > 0);
    }

    /// A file over the worker limit is checked on the calling thread, after the
    /// workers, with the same answer and order as checking one by one.
    #[cfg(windows)]
    #[test]
    fn a_large_file_is_checked_off_the_workers_with_the_same_answer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut before = Entries::new();
        for number in 0..30 {
            let name = format!("f{number:02}.txt");
            let text = format!("line {number}\n");
            std::fs::write(root.join(&name), &text).unwrap();
            before.insert(name, git_blob_id(text.as_bytes()).unwrap());
        }
        let large = vec![b'x'; PARALLEL_BYTES_CAP as usize + 1];
        std::fs::write(root.join("f15.txt"), &large).unwrap();
        before.insert("f15.txt".into(), git_blob_id(&large).unwrap());
        let paths: Vec<&String> = before.keys().collect();
        let project = ProjectPaths::new(&root);
        let answers = on_disk_all(&with_time(&project), &before, &paths);
        assert!(answers.iter().all(|answer| *answer == OnDisk::Unchanged));
        let here = std::thread::current().id();
        let seen = seen_under(&root);
        let large_checks: Vec<_> = seen.iter().filter(|(path, _)| path == "f15.txt").collect();
        assert_eq!(large_checks.len(), 1);
        assert_eq!(
            large_checks[0].1, here,
            "the large file is read on this thread"
        );
        assert!(
            seen.iter()
                .any(|(path, thread)| path != "f15.txt" && *thread != here),
            "the other files are read on the workers"
        );
        assert_eq!(seen.len(), paths.len());
    }
}
