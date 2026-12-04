//! Review & clean delete: what a kept link points to stays too (review round
//! 2, L1; owner rule "never deletes the links themselves or what they point
//! to").
//!
//! Every link in a reviewed list stays ([`KeptReason::Link`]). This module
//! reads where each one points **from its reparse data, without following
//! it**: the link is opened with `FILE_FLAG_OPEN_REPARSE_POINT` and its target
//! is read with `FSCTL_GET_REPARSE_POINT`. Junctions, symbolic links (absolute
//! and relative) and WSL symbolic links are understood.
//!
//! - A target at or below the reviewed folder keeps every candidate at or
//!   below it, as [`KeptReason::LinkTarget`] ("a link points here").
//! - A target at the reviewed folder itself, or at a folder above it, holds the
//!   whole reviewed folder, so it keeps every candidate: the whole list stays
//!   (a "link hold", [`LinkTargetKeeps::whole_list_links`]). The AI Connector
//!   can pass a hold made only by such readable links, and only after a second
//!   opinion answered Yes for that exact list and the person confirmed
//!   ([`LinkTargetKeeps::lift_whole_list`]): every other candidate can then be
//!   deleted, while the links themselves still stay and are never followed.
//! - A target elsewhere, outside the reviewed folder, keeps nothing more.
//! - A target that doesn't exist (a dangling link) keeps nothing more: there
//!   is nothing there to delete.
//! - A link whose target can't be read is reported as
//!   [`KeptReason::UnreadLink`]. Its real target could be anywhere in the
//!   reviewed folder, so every candidate stays as
//!   [`KeptReason::BesideUnreadLink`]. A folder on the way to a target that
//!   can't be read (anything but "not found") counts the same way.
//!
//! A target reached through another link is resolved through that link's own
//! reparse data too (a chain, at most [`MAX_HOPS`] links long; a longer chain
//! or a loop counts as unreadable). On a local drive, each folder on the way
//! to a target (except the reviewed folder and the folders above it, which are
//! named the way the scan named every file) is read the same way, so a target
//! such as `D:\alias\x` where `D:\alias` is a junction back into the project
//! is recognised. Nothing is ever opened through a link, and nothing on a
//! network location is read.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

use crate::review_delete::{KeptReason, ReviewDeleteKept};

/// The most links followed, by their reparse data, from one link to its
/// final target.
pub const MAX_HOPS: usize = 32;

/// Where one link points, as its reparse data says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RawTarget {
    /// A Windows path (junction or symbolic link). `relative` is the symbolic
    /// link's relative flag.
    Windows { path: String, relative: bool },
    /// A WSL symbolic link: a POSIX path, UTF-8.
    Posix(String),
    /// A reparse point that isn't a link (it has no target), such as a
    /// deduplicated or compressed file.
    NotALink,
}

/// Why a link's target can't be told. The words show in test failures and
/// debug output only: on screen, the link is listed as one Code Hangar
/// couldn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unreadable(#[allow(dead_code)] pub String);

/// Stable local filesystem identity used only to prove that two differently
/// spelled paths name one object. A spelling never gains authority merely
/// because its lowercased text matches another spelling.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct NativePathIdentity {
    volume_id: String,
    file_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PathAuthority {
    key: String,
    identity: Option<NativePathIdentity>,
}

impl PathAuthority {
    fn read(path: &Path, reader: &dyn ReparseReader) -> Self {
        let path = normalize(path);
        let key = path_key(&path);
        let identity = reader.native_identity(&path).ok().flatten();
        Self { key, identity }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthorityMatch {
    Yes,
    No,
    /// The spellings differ only by case, but no native identity proves
    /// whether this is an ordinary alias or a case-sensitive sibling.
    Ambiguous,
}

/// Reads a link's reparse data. A trait so tests can stand in for the disk.
pub(crate) trait ReparseReader {
    /// The raw target of the link at `path`, without following it.
    fn read(&self, path: &Path) -> io::Result<RawTarget>;
    /// `Ok(Some(true))` when `path` itself is a reparse point,
    /// `Ok(Some(false))` when it is a plain entry, `Ok(None)` only when it
    /// doesn't exist. Any other failure to read it is an error, never
    /// "missing". Never follows `path`.
    fn is_reparse(&self, path: &Path) -> io::Result<Option<bool>>;
    /// The drive paths (`C:\`) of a volume GUID path (`\\?\Volume{..}\`).
    fn volume_drive(&self, volume: &str) -> Option<PathBuf>;
    /// True when a drive-letter path is on a local (not network) drive.
    fn is_local_drive(&self, path: &Path) -> bool;
    /// The long form of a path holding short (8.3) names, when it exists.
    fn long_path(&self, path: &Path) -> Option<PathBuf>;
    /// Volume + file identity of the exact no-follow object. `None` means the
    /// path is absent or outside the local identity domain.
    fn native_identity(&self, _path: &Path) -> io::Result<Option<NativePathIdentity>> {
        Ok(None)
    }
}

/// A link, read without following it, whose target is the reviewed folder
/// itself or a folder above it: it keeps the whole list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeListLink {
    /// The link, as the scan named it.
    pub link: PathBuf,
    /// Where it finally points (normalized, never opened).
    pub target: PathBuf,
    /// 0: the reviewed folder itself; 1: the folder holding it; and so on.
    pub levels_above: usize,
}

/// What the kept links of one reviewed list keep beyond themselves.
#[derive(Debug, Default, Clone)]
pub struct LinkTargetKeeps {
    /// Targets strictly below the reviewed folder.
    targets: Vec<PathAuthority>,
    /// The reviewed folder, when a readable link points to it or
    /// to a folder above it.
    whole_list_root: Option<PathAuthority>,
    /// Those links, sorted by path key.
    whole_list: Vec<WholeListLink>,
    /// The whole-list hold was lifted for this list (see `lift_whole_list`).
    whole_list_lifted: bool,
    /// Folders kept whole because a link's target couldn't be read: always the
    /// reviewed folder.
    unread_folders: Vec<PathAuthority>,
    /// The links whose target couldn't be read.
    unread_links: Vec<PathAuthority>,
    /// The reviewed folder was named with a short (8.3) name: that spelling
    /// (lower case) and its long form. Link targets are long (a junction
    /// stores the long name, and a short target is expanded), so every path
    /// the scan named under the short spelling is compared in its long form
    /// (DI-10). Worked out once per list.
    root_spelling: Option<(String, String)>,
}

/// The domain of [`LinkTargetKeeps::link_hold_subject`].
const LINK_HOLD_DOMAIN: &str = "codehangar/link-hold/1";

/// The domain of [`LinkTargetKeeps::fingerprint`].
const LINK_TARGETS_DOMAIN: &str = "codehangar/link-targets/1";

impl LinkTargetKeeps {
    /// Read where every kept link ([`KeptReason::Link`]) in `kept` points,
    /// from the disk, without following any of them.
    pub fn read(target_root: &Path, kept: &[ReviewDeleteKept]) -> Self {
        Self::read_with(target_root, kept, &NativeReader)
    }

    pub(crate) fn read_with(
        target_root: &Path,
        kept: &[ReviewDeleteKept],
        reader: &dyn ReparseReader,
    ) -> Self {
        let listed_links: Vec<&Path> = kept
            .iter()
            .filter(|kept| kept.reason == KeptReason::Link)
            .map(|kept| kept.path.as_path())
            .collect();
        let mut keeps = Self::default();
        if listed_links.is_empty() {
            return keeps;
        }
        let (root_path, root_spelling) = long_root(target_root, reader);
        keeps.root_spelling = root_spelling;
        let root = PathAuthority::read(&root_path, reader);
        let mut links: Vec<(PathBuf, PathAuthority)> = Vec::with_capacity(listed_links.len());
        for link in listed_links {
            let link = keeps.long_spelling(link);
            let authority = PathAuthority::read(&link, reader);
            if links
                .iter()
                .any(|(_, known)| same_authority(known, &authority) == AuthorityMatch::Yes)
            {
                continue;
            }
            links.push((link, authority));
        }
        let link_keys: Vec<PathAuthority> = links
            .iter()
            .map(|(_, authority)| authority.clone())
            .collect();
        let mut resolver = Resolver {
            reader,
            root: &root,
            link_keys: &link_keys,
            cache: HashMap::new(),
        };
        for (link, link_authority) in links {
            let resolved = match resolver.final_target(&link) {
                Ok(Some(target)) => {
                    let target_authority = PathAuthority::read(&target, reader);
                    let root_in_target = at_or_inside_authority(&root, &target_authority, reader);
                    let target_in_root = at_or_inside_authority(&target_authority, &root, reader);
                    if matches!(root_in_target, AuthorityMatch::Ambiguous)
                        || matches!(target_in_root, AuthorityMatch::Ambiguous)
                    {
                        Err(Unreadable(
                            "a case-only target could not be bound to one native object"
                                .to_string(),
                        ))
                    } else if root_in_target == AuthorityMatch::Yes {
                        // The reviewed folder itself, or a folder above it
                        // that holds all of it: the whole list stays.
                        keeps.whole_list_root = Some(root.clone());
                        keeps.whole_list.push(WholeListLink {
                            link: link.clone(),
                            levels_above: key_depth(&root.key)
                                .saturating_sub(key_depth(&target_authority.key)),
                            target,
                        });
                        Ok(())
                    } else if target_in_root == AuthorityMatch::Yes {
                        keeps.targets.push(target_authority);
                        Ok(())
                    } else {
                        Ok(())
                    }
                }
                // Not a link at all (no target): nothing more stays.
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            if resolved.is_err() {
                if !keeps
                    .unread_links
                    .iter()
                    .any(|known| same_authority(known, &link_authority) == AuthorityMatch::Yes)
                {
                    keeps.unread_links.push(link_authority);
                }
                if !keeps
                    .unread_folders
                    .iter()
                    .any(|known| same_authority(known, &root) == AuthorityMatch::Yes)
                {
                    // The real target could be anywhere in the reviewed
                    // folder, so everything in it stays.
                    keeps.unread_folders.push(root.clone());
                }
            }
        }
        keeps
            .targets
            .sort_by(|left, right| left.key.cmp(&right.key));
        dedup_authorities(&mut keeps.targets);
        keeps
            .whole_list
            .sort_by_key(|link| (path_key(&link.link), path_key(&link.target)));
        keeps
            .unread_folders
            .sort_by(|left, right| left.key.cmp(&right.key));
        dedup_authorities(&mut keeps.unread_folders);
        keeps
            .unread_links
            .sort_by(|left, right| left.key.cmp(&right.key));
        dedup_authorities(&mut keeps.unread_links);
        keeps
    }

    /// The readable links that keep the whole list because they point to the
    /// reviewed folder itself or to a folder above it, sorted by path.
    pub fn whole_list_links(&self) -> &[WholeListLink] {
        &self.whole_list
    }

    /// How many links in the list couldn't be read.
    pub fn unread_count(&self) -> usize {
        self.unread_links.len()
    }

    /// What a pass of this list's link hold is bound to: the reviewed folder
    /// and every link that holds the whole list, with where each points.
    /// `None` when no link holds the whole list, or when any link couldn't be
    /// read: an unreadable link could point anywhere, so it is never passed.
    pub fn link_hold_subject(&self) -> Option<String> {
        let root = self.whole_list_root.as_ref()?;
        if self.whole_list.is_empty() || !self.unread_links.is_empty() {
            return None;
        }
        let mut hasher = blake3::Hasher::new();
        let mut put = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        put(LINK_HOLD_DOMAIN.as_bytes());
        put(root.key.as_bytes());
        for link in &self.whole_list {
            put(path_key(&link.link).as_bytes());
            put(path_key(&link.target).as_bytes());
        }
        Some(hasher.finalize().to_hex().to_string())
    }

    /// Pass the whole-list hold, only when `subject` is still exactly this
    /// list's [`Self::link_hold_subject`]. The links themselves still stay
    /// and are never followed; a target strictly inside the reviewed folder
    /// (another link's) still keeps what it holds. False, and nothing
    /// changes, otherwise.
    pub fn lift_whole_list(&mut self, subject: &str) -> bool {
        if self.link_hold_subject().as_deref() != Some(subject) {
            return false;
        }
        self.whole_list_lifted = true;
        true
    }

    /// `path` as compared here: under a reviewed folder named with a short
    /// name, the same path under that folder's long name. Text only.
    fn long_spelling(&self, path: &Path) -> PathBuf {
        let Some((short, long)) = &self.root_spelling else {
            return path.to_path_buf();
        };
        let key = path_key(&normalize(path));
        if !at_or_inside_key(&key.to_lowercase(), short) {
            return path.to_path_buf();
        }
        let below: Vec<&str> = key.split('\\').skip(short.split('\\').count()).collect();
        if below.is_empty() {
            PathBuf::from(long)
        } else {
            PathBuf::from(format!("{long}\\{}", below.join("\\")))
        }
    }

    /// Why a candidate at `path` stays because of a link, if it does.
    pub fn reason_for(&self, path: &Path) -> Option<KeptReason> {
        let path = self.long_spelling(path);
        let authority = PathAuthority::read(&path, &NativeReader);
        let whole_list = self
            .whole_list_root
            .as_ref()
            .filter(|_| !self.whole_list_lifted);
        if self.targets.iter().chain(whole_list).any(|target| {
            at_or_inside_authority(&authority, target, &NativeReader) != AuthorityMatch::No
        }) {
            Some(KeptReason::LinkTarget)
        } else if self.unread_folders.iter().any(|folder| {
            at_or_inside_authority(&authority, folder, &NativeReader) != AuthorityMatch::No
        }) {
            Some(KeptReason::BesideUnreadLink)
        } else {
            None
        }
    }

    /// Report each link whose target couldn't be read as
    /// [`KeptReason::UnreadLink`] instead of [`KeptReason::Link`].
    pub fn mark_unread_links(&self, kept: &mut [ReviewDeleteKept]) {
        for entry in kept.iter_mut() {
            let authority = PathAuthority::read(&self.long_spelling(&entry.path), &NativeReader);
            if entry.reason == KeptReason::Link
                && self
                    .unread_links
                    .iter()
                    .any(|unread| same_authority(unread, &authority) != AuthorityMatch::No)
            {
                entry.reason = KeptReason::UnreadLink;
            }
        }
    }

    /// A fingerprint of everything the links keep, as read: where each
    /// readable link points (inside the folder, or holding the whole list)
    /// and which links couldn't be read. Whether a hold was lifted isn't part
    /// of it, so the list's own check and a later re-read compare equal when
    /// nothing on disk changed.
    pub fn fingerprint(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        let mut put = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        put(LINK_TARGETS_DOMAIN.as_bytes());
        put(&(self.targets.len() as u64).to_le_bytes());
        for target in &self.targets {
            put(target.key.as_bytes());
        }
        put(self
            .whole_list_root
            .as_ref()
            .map_or("", |root| root.key.as_str())
            .as_bytes());
        put(&(self.whole_list.len() as u64).to_le_bytes());
        for link in &self.whole_list {
            put(path_key(&link.link).as_bytes());
            put(path_key(&link.target).as_bytes());
        }
        put(&(self.unread_folders.len() as u64).to_le_bytes());
        for folder in &self.unread_folders {
            put(folder.key.as_bytes());
        }
        put(&(self.unread_links.len() as u64).to_le_bytes());
        for link in &self.unread_links {
            put(link.key.as_bytes());
        }
        hasher.finalize().to_hex().to_string()
    }

    /// True when no link keeps anything beyond itself.
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
            && (self.whole_list_root.is_none() || self.whole_list_lifted)
            && self.unread_folders.is_empty()
    }
}

struct Resolver<'a> {
    reader: &'a dyn ReparseReader,
    root: &'a PathAuthority,
    /// Every kept link in the list: a target at or below one is resolved
    /// through it.
    link_keys: &'a [PathAuthority],
    /// Raw target of each link read so far, by native identity when one is
    /// available, otherwise by exact case-preserving spelling.
    cache: HashMap<ObjectAuthorityKey, Result<Option<PathBuf>, Unreadable>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ObjectAuthorityKey {
    Native(NativePathIdentity),
    Spelling(String),
}

impl Resolver<'_> {
    /// The absolute target one link names, resolved against the link's own
    /// folder when it is relative. `Ok(None)`: a reparse point with no target.
    fn one_hop(&mut self, link: &Path) -> Result<Option<PathBuf>, Unreadable> {
        let authority = PathAuthority::read(link, self.reader);
        let key = authority.identity.map_or_else(
            || ObjectAuthorityKey::Spelling(authority.key),
            ObjectAuthorityKey::Native,
        );
        if let Some(known) = self.cache.get(&key) {
            return known.clone();
        }
        let resolved = match self.reader.read(link) {
            Ok(RawTarget::NotALink) => Ok(None),
            Ok(raw) => absolute_target(link, &raw, self.reader).map(Some),
            Err(error) => Err(Unreadable(error.to_string())),
        };
        self.cache.insert(key, resolved.clone());
        resolved
    }

    /// Where `link` finally points: through every link on the way, at most
    /// [`MAX_HOPS`] of them.
    fn final_target(&mut self, link: &Path) -> Result<Option<PathBuf>, Unreadable> {
        let Some(mut target) = self.one_hop(link)? else {
            return Ok(None);
        };
        let mut seen: HashSet<ObjectAuthorityKey> = HashSet::new();
        for _ in 0..MAX_HOPS {
            let authority = PathAuthority::read(&target, self.reader);
            let key = authority.identity.map_or_else(
                || ObjectAuthorityKey::Spelling(authority.key),
                ObjectAuthorityKey::Native,
            );
            if !seen.insert(key) {
                return Err(Unreadable("the links point at each other".to_string()));
            }
            match self.next_link_on_the_way(&target)? {
                None => return Ok(Some(target)),
                Some((through, rest)) => match self.one_hop(&through)? {
                    // A reparse point that isn't a link is a plain folder
                    // for this purpose.
                    None => return Ok(Some(target)),
                    Some(next) => target = join_rest(&next, &rest),
                },
            }
        }
        Err(Unreadable("too many links in a row".to_string()))
    }

    /// The first link on the way to `target`, and the part of `target` below
    /// it. A kept link always counts; on a local drive, each other folder on
    /// the way (except the reviewed folder and those above it) is read
    /// without following it. Anything missing ends the walk: the rest of the
    /// path doesn't exist. A folder that can't be read (access denied, in
    /// use) makes the target unreadable: a link could be hiding there.
    fn next_link_on_the_way(
        &mut self,
        target: &Path,
    ) -> Result<Option<(PathBuf, Vec<String>)>, Unreadable> {
        let components: Vec<Component<'_>> = target.components().collect();
        let mut prefix = PathBuf::new();
        let local = self.reader.is_local_drive(target);
        for (index, component) in components.iter().enumerate() {
            prefix.push(component.as_os_str());
            if !matches!(component, Component::Normal(_)) {
                continue;
            }
            let authority = PathAuthority::read(&prefix, self.reader);
            // The reviewed folder itself and the folders above it are named
            // the way the scan named every candidate: they are not resolved.
            let root_or_above =
                at_or_inside_authority(self.root, &authority, self.reader) != AuthorityMatch::No;
            let is_known_link = self
                .link_keys
                .iter()
                .any(|known| same_authority(known, &authority) == AuthorityMatch::Yes);
            let is_link = if is_known_link {
                true
            } else if root_or_above || !local {
                // Nothing on a network location is read.
                false
            } else {
                match self.reader.is_reparse(&prefix) {
                    Ok(Some(is_link)) => is_link,
                    Ok(None) => return Ok(None),
                    Err(error) => return Err(Unreadable(error.to_string())),
                }
            };
            if is_link {
                let rest = components[index + 1..]
                    .iter()
                    .map(|part| part.as_os_str().to_string_lossy().to_string())
                    .collect();
                return Ok(Some((prefix, rest)));
            }
        }
        Ok(None)
    }
}

fn join_rest(base: &Path, rest: &[String]) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in rest {
        path.push(part);
    }
    normalize(&path)
}

/// Turn a raw target into an absolute, normalized Windows path.
fn absolute_target(
    link: &Path,
    raw: &RawTarget,
    reader: &dyn ReparseReader,
) -> Result<PathBuf, Unreadable> {
    let folder = link
        .parent()
        .ok_or_else(|| Unreadable("the link has no folder".to_string()))?;
    let path = match raw {
        RawTarget::NotALink => return Err(Unreadable("not a link".to_string())),
        RawTarget::Windows { path, relative } => {
            if path.is_empty() {
                return Err(Unreadable("the link names no target".to_string()));
            }
            if *relative {
                if path.starts_with('\\') {
                    // Rooted on the link's own drive.
                    let drive = drive_of(link)
                        .ok_or_else(|| Unreadable("the link's drive is unknown".to_string()))?;
                    PathBuf::from(format!("{drive}{path}"))
                } else {
                    folder.join(path)
                }
            } else {
                nt_to_win32(path, reader)?
            }
        }
        RawTarget::Posix(path) => {
            if path.is_empty() {
                return Err(Unreadable("the link names no target".to_string()));
            }
            if let Some(rest) = path.strip_prefix('/') {
                // `/mnt/c/...` is drive C:; any other absolute path lives
                // inside WSL, outside every Windows folder.
                let mut parts = rest.split('/');
                match (parts.next(), parts.next()) {
                    (Some("mnt"), Some(drive))
                        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() =>
                    {
                        let rest: Vec<&str> = parts.collect();
                        PathBuf::from(format!(
                            "{}:\\{}",
                            drive.to_ascii_uppercase(),
                            rest.join("\\")
                        ))
                    }
                    _ => PathBuf::from(format!("\\\\wsl$\\{}", rest.replace('/', "\\"))),
                }
            } else {
                folder.join(path.replace('/', "\\"))
            }
        }
    };
    let path = normalize(&path);
    // A short (8.3) name is expanded when the target exists on the link's
    // own drive, so it compares with the long names the scan recorded.
    if path.to_string_lossy().contains('~') && drive_of(&path) == drive_of(link) {
        if let Some(long) = reader.long_path(&path) {
            return Ok(normalize(&long));
        }
    }
    Ok(path)
}

/// The reviewed folder in its long form, and, when it was named with a short
/// (8.3) name, that spelling (lower case) with the long one. A name Windows
/// can't expand stays as written.
fn long_root(root: &Path, reader: &dyn ReparseReader) -> (PathBuf, Option<(String, String)>) {
    let written = normalize(root);
    let written_key = path_key(&written);
    if !written_key.contains('~') {
        return (written, None);
    }
    let Some(long) = reader.long_path(&written).map(|long| normalize(&long)) else {
        return (written, None);
    };
    let long_key = path_key(&long);
    if long_key == written_key || long_key.split('\\').count() != written_key.split('\\').count() {
        return (written, None);
    }
    (long, Some((written_key.to_lowercase(), long_key)))
}

/// `\??\C:\x` → `C:\x`; `\??\UNC\server\share` → `\\server\share`;
/// `\??\Volume{guid}\x` → the volume's drive + `x`.
fn nt_to_win32(path: &str, reader: &dyn ReparseReader) -> Result<PathBuf, Unreadable> {
    let rest = path
        .strip_prefix(r"\??\")
        .or_else(|| path.strip_prefix(r"\\?\"))
        .unwrap_or(path);
    if let Some(unc) = rest.strip_prefix("UNC\\") {
        return Ok(PathBuf::from(format!("\\\\{unc}")));
    }
    if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case("Volume{") {
        let end = rest
            .find('}')
            .ok_or_else(|| Unreadable("a volume name Code Hangar can't read".to_string()))?;
        let volume = format!("\\\\?\\{}\\", &rest[..=end]);
        let drive = reader
            .volume_drive(&volume)
            .ok_or_else(|| Unreadable("a drive without a letter".to_string()))?;
        let below = rest[end + 1..].trim_start_matches('\\');
        return Ok(if below.is_empty() {
            drive
        } else {
            drive.join(below)
        });
    }
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Ok(PathBuf::from(rest));
    }
    Err(Unreadable(format!(
        "a target Code Hangar can't place ({rest})"
    )))
}

fn drive_of(path: &Path) -> Option<String> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(format!("{}:", (letter as char).to_ascii_uppercase()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Resolve `.` and `..` lexically, never above the root.
fn normalize(path: &Path) -> PathBuf {
    let mut out: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out.iter().map(|part| part.as_os_str()).collect()
}

/// An authority key: `\\?\` stripped, `/` as `\`, drive letter normalised,
/// and every filesystem component's case preserved.
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\UNC\").map_or_else(
        || text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
        |unc| format!("\\\\{unc}"),
    );
    let text = text.replace('/', "\\");
    let text = text.trim_end_matches('\\');
    if text.len() >= 2 && text.as_bytes()[0].is_ascii_alphabetic() && text.as_bytes()[1] == b':' {
        format!("{}{}", text[..1].to_ascii_uppercase(), &text[1..])
    } else {
        text.to_string()
    }
}

/// How many parts a path key has (`c:\a\b` has 3).
fn key_depth(key: &str) -> usize {
    key.split('\\').filter(|part| !part.is_empty()).count()
}

fn at_or_inside_key(key: &str, root: &str) -> bool {
    key == root
        || (key.len() > root.len() && key.starts_with(root) && key.as_bytes()[root.len()] == b'\\')
}

/// Each character upper-cased the simple way (one character for one), the way
/// NTFS compares names: `ς`, `σ` and `Σ` are one letter, and so are `µ` and
/// `Μ`, although `str::to_lowercase` keeps them apart (DI-11).
fn simple_upper(key: &str) -> String {
    key.chars()
        .map(|ch| {
            let mut upper = ch.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => ch,
            }
        })
        .collect()
}

/// The two spellings may name one object: equal without case by either fold.
fn may_be_same_spelling(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase() || simple_upper(left) == simple_upper(right)
}

/// A spelling Windows may read as another one although the text differs
/// beyond case: a short (8.3) name, or letters outside ASCII.
fn has_unusual_spelling(key: &str) -> bool {
    key.contains('~') || !key.is_ascii()
}

/// The first parts of `path`, as many as `root` has, may name the same folders
/// as `root`: each pair is the same without case, or one of the pair is an
/// unusual spelling. Two plain names that differ (`a` and `vendor`) prove the
/// path is elsewhere without asking the disk.
fn parts_may_alias(path: &str, root: &str) -> bool {
    let root_parts: Vec<&str> = root.split('\\').collect();
    let path_parts: Vec<&str> = path.split('\\').collect();
    path_parts.len() >= root_parts.len()
        && root_parts.iter().zip(&path_parts).all(|(root, path)| {
            may_be_same_spelling(root, path)
                || has_unusual_spelling(root)
                || has_unusual_spelling(path)
        })
}

fn same_authority(left: &PathAuthority, right: &PathAuthority) -> AuthorityMatch {
    if left.key == right.key {
        return AuthorityMatch::Yes;
    }
    if !may_be_same_spelling(&left.key, &right.key) {
        // Text alone says nothing when one of them holds a short name or
        // letters outside ASCII: one native identity still proves an alias.
        // Without both identities such a spelling can't be called "elsewhere" (BV-11):
        // it stays Ambiguous, the side that keeps more.
        if has_unusual_spelling(&left.key) || has_unusual_spelling(&right.key) {
            return match (&left.identity, &right.identity) {
                (Some(left), Some(right)) if left == right => AuthorityMatch::Yes,
                (Some(_), Some(_)) => AuthorityMatch::No,
                _ => AuthorityMatch::Ambiguous,
            };
        }
        return AuthorityMatch::No;
    }
    match (&left.identity, &right.identity) {
        (Some(left), Some(right)) if left == right => AuthorityMatch::Yes,
        (Some(_), Some(_)) => AuthorityMatch::No,
        _ => AuthorityMatch::Ambiguous,
    }
}

/// Component-bounded containment. Exact spelling is authoritative. A
/// case-only spelling difference is accepted only when the ancestor-sized
/// prefix and `root` have one matching native identity.
fn at_or_inside_authority(
    path: &PathAuthority,
    root: &PathAuthority,
    reader: &dyn ReparseReader,
) -> AuthorityMatch {
    if at_or_inside_key(&path.key, &root.key) {
        return AuthorityMatch::Yes;
    }
    let root_components = Path::new(&root.key).components().count();
    let path_components = Path::new(&path.key).components().count();
    let folded_inside = at_or_inside_key(&path.key.to_lowercase(), &root.key.to_lowercase())
        || at_or_inside_key(&simple_upper(&path.key), &simple_upper(&root.key));
    if !folded_inside {
        // Text alone isn't proof of "elsewhere" for a short (8.3) name or
        // letters outside ASCII: compare the native identity of the
        // root-sized part of the path with the root's (DI-10, DI-11). An
        // 8.3 alias never changes how many parts a path has. Only these rare
        // spellings pay for the read.
        if path_components < root_components || !parts_may_alias(&path.key, &root.key) {
            return AuthorityMatch::No;
        }
        // DV-9: the spellings may name the same folders, but the root's identity
        // couldn't be read, so nothing proves "elsewhere": Ambiguous, the side that
        // keeps more (as same_authority does, BV-11).
        if root.identity.is_none() {
            return AuthorityMatch::Ambiguous;
        }
    }
    let prefix: PathBuf = Path::new(&path.key)
        .components()
        .take(root_components)
        .map(|component| component.as_os_str())
        .collect();
    let prefix = PathAuthority::read(&prefix, reader);
    // DV-9 / EV-4, the other side: the path's own part couldn't be identified
    // either, so with spellings that may alias nothing proves "elsewhere".
    // Stated here, not left to how `same_authority` treats a missing identity.
    if !folded_inside && prefix.identity.is_none() && prefix.key != root.key {
        return AuthorityMatch::Ambiguous;
    }
    same_authority(&prefix, root)
}

/// Remove only exact spellings or aliases proved by one native identity.
/// Case-only entries without such proof remain separate and therefore fail
/// closed instead of being silently collapsed.
fn dedup_authorities(authorities: &mut Vec<PathAuthority>) {
    let mut unique: Vec<PathAuthority> = Vec::with_capacity(authorities.len());
    for authority in authorities.drain(..) {
        if !unique
            .iter()
            .any(|known| same_authority(known, &authority) == AuthorityMatch::Yes)
        {
            unique.push(authority);
        }
    }
    *authorities = unique;
}

/// Parse a `REPARSE_DATA_BUFFER` as `FSCTL_GET_REPARSE_POINT` returns it.
pub(crate) fn parse_reparse_buffer(buffer: &[u8]) -> io::Result<RawTarget> {
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
    const IO_REPARSE_TAG_LX_SYMLINK: u32 = 0xA000_001D;
    const NAME_SURROGATE: u32 = 0x2000_0000;
    const SYMLINK_FLAG_RELATIVE: u32 = 1;

    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let u16_at = |at: usize| -> io::Result<u16> {
        buffer
            .get(at..at + 2)
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .ok_or_else(|| bad("the link's data is too short"))
    };
    let u32_at = |at: usize| -> io::Result<u32> {
        buffer
            .get(at..at + 4)
            .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            .ok_or_else(|| bad("the link's data is too short"))
    };
    let tag = u32_at(0)?;
    let data_length = u16_at(4)? as usize;
    let data = buffer
        .get(8..8 + data_length)
        .ok_or_else(|| bad("the link's data is too short"))?;
    let name = |path_buffer: usize, offset: u16, length: u16| -> io::Result<String> {
        let start = path_buffer + offset as usize;
        let end = start + length as usize;
        if !length.is_multiple_of(2) {
            return Err(bad("the link's name is malformed"));
        }
        let bytes = data
            .get(start..end)
            .ok_or_else(|| bad("the link's name is outside its data"))?;
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16(&units).map_err(|_| bad("the link's name isn't valid text"))
    };
    let pick = |path_buffer: usize| -> io::Result<String> {
        let substitute = name(path_buffer, u16_at(8)?, u16_at(10)?)?;
        if !substitute.is_empty() {
            return Ok(substitute);
        }
        name(path_buffer, u16_at(12)?, u16_at(14)?)
    };
    match tag {
        IO_REPARSE_TAG_MOUNT_POINT => Ok(RawTarget::Windows {
            path: pick(8)?,
            relative: false,
        }),
        IO_REPARSE_TAG_SYMLINK => {
            let flags = u32_at(16)?;
            Ok(RawTarget::Windows {
                path: pick(12)?,
                relative: flags & SYMLINK_FLAG_RELATIVE != 0,
            })
        }
        IO_REPARSE_TAG_LX_SYMLINK => {
            let text = data
                .get(4..)
                .ok_or_else(|| bad("the link's data is too short"))?;
            let text =
                std::str::from_utf8(text).map_err(|_| bad("the link's name isn't valid text"))?;
            Ok(RawTarget::Posix(text.trim_end_matches('\0').to_string()))
        }
        tag if tag & NAME_SURROGATE != 0 => Err(bad("a kind of link Code Hangar can't read")),
        _ => Ok(RawTarget::NotALink),
    }
}

/// The disk, read without following anything.
struct NativeReader;

#[cfg(windows)]
impl ReparseReader for NativeReader {
    fn read(&self, path: &Path) -> io::Result<RawTarget> {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt as _;
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::IO::DeviceIoControl;

        const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
        const FILE_READ_ATTRIBUTES: u32 = 0x0080;
        const FILE_SHARE_ALL: u32 = 0x0000_0007;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        const MAXIMUM_REPARSE_DATA_BUFFER_SIZE: usize = 16 * 1024;

        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            )
            .open(path)?;
        let mut buffer = vec![0u8; MAXIMUM_REPARSE_DATA_BUFFER_SIZE];
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle() as _,
                FSCTL_GET_REPARSE_POINT,
                std::ptr::null(),
                0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        buffer.truncate(returned as usize);
        parse_reparse_buffer(&buffer)
    }

    fn is_reparse(&self, path: &Path) -> io::Result<Option<bool>> {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        const ERROR_PATH_NOT_FOUND: i32 = 3;
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Ok(Some(
                metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0,
            )),
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(ERROR_PATH_NOT_FOUND) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn volume_drive(&self, volume: &str) -> Option<PathBuf> {
        use windows_sys::Win32::Storage::FileSystem::GetVolumePathNamesForVolumeNameW;
        let wide: Vec<u16> = volume.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buffer = vec![0u16; 1024];
        let mut needed = 0u32;
        let ok = unsafe {
            GetVolumePathNamesForVolumeNameW(
                wide.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return None;
        }
        let end = buffer.iter().position(|unit| *unit == 0)?;
        (end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..end])))
    }

    fn is_local_drive(&self, path: &Path) -> bool {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_FIXED: u32 = 3;
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_RAMDISK: u32 = 6;
        let Some(drive) = drive_of(path) else {
            return false;
        };
        let wide: Vec<u16> = format!("{drive}\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        matches!(
            unsafe { GetDriveTypeW(wide.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        )
    }

    fn long_path(&self, path: &Path) -> Option<PathBuf> {
        use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
        if !self.is_local_drive(path) {
            return None;
        }
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut buffer = vec![0u16; 32_768];
        let length =
            unsafe { GetLongPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        if length == 0 || length as usize >= buffer.len() {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..length as usize],
        )))
    }

    fn native_identity(&self, path: &Path) -> io::Result<Option<NativePathIdentity>> {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt as _;
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };

        const FILE_READ_ATTRIBUTES: u32 = 0x0080;
        const FILE_SHARE_ALL: u32 = 0x0000_0007;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        const ERROR_FILE_NOT_FOUND: i32 = 2;
        const ERROR_PATH_NOT_FOUND: i32 = 3;

        if !self.is_local_drive(path) {
            return Ok(None);
        }
        let file = match OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            )
            .open(path)
        {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || matches!(
                        error.raw_os_error(),
                        Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
                    ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let file_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
        Ok(Some(NativePathIdentity {
            volume_id: info.dwVolumeSerialNumber.to_string(),
            file_id: file_id.to_string(),
        }))
    }
}

#[cfg(not(windows))]
impl ReparseReader for NativeReader {
    fn read(&self, path: &Path) -> io::Result<RawTarget> {
        let target = std::fs::read_link(path)?;
        Ok(RawTarget::Windows {
            relative: target.is_relative(),
            path: target.to_string_lossy().to_string(),
        })
    }

    fn is_reparse(&self, path: &Path) -> io::Result<Option<bool>> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Ok(Some(metadata.file_type().is_symlink())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn volume_drive(&self, _volume: &str) -> Option<PathBuf> {
        None
    }

    fn is_local_drive(&self, _path: &Path) -> bool {
        false
    }

    fn long_path(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests;
