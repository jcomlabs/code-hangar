use super::*;
use std::cell::RefCell;

const ROOT: &str = r"C:\Projects\app";

fn p(relative: &str) -> PathBuf {
    if relative.is_empty() {
        PathBuf::from(ROOT)
    } else {
        PathBuf::from(format!(r"{ROOT}\{relative}"))
    }
}

/// A stand-in disk: links and their raw targets, nothing else.
#[derive(Default)]
struct FakeDisk {
    links: HashMap<String, Result<RawTarget, String>>,
    /// Folders whose entry can't be read (access denied).
    denied: HashSet<String>,
    volumes: HashMap<String, PathBuf>,
    reads: RefCell<Vec<String>>,
    /// Long forms of short (8.3) spellings, by path key.
    long: HashMap<String, PathBuf>,
    /// Native identities, by path key.
    identities: HashMap<String, NativePathIdentity>,
}

impl FakeDisk {
    fn junction(mut self, link: PathBuf, target: &str) -> Self {
        self.links.insert(
            path_key(&link),
            Ok(RawTarget::Windows {
                path: format!(r"\??\{target}"),
                relative: false,
            }),
        );
        self
    }

    fn symlink(mut self, link: PathBuf, target: &str, relative: bool) -> Self {
        self.links.insert(
            path_key(&link),
            Ok(RawTarget::Windows {
                path: target.to_string(),
                relative,
            }),
        );
        self
    }

    fn raw(mut self, link: PathBuf, raw: RawTarget) -> Self {
        self.links.insert(path_key(&link), Ok(raw));
        self
    }

    fn unreadable(mut self, link: PathBuf) -> Self {
        self.links
            .insert(path_key(&link), Err("access is denied".to_string()));
        self
    }
}

impl ReparseReader for FakeDisk {
    fn read(&self, path: &Path) -> io::Result<RawTarget> {
        self.reads.borrow_mut().push(path_key(path));
        match self.links.get(&path_key(path)) {
            Some(Ok(raw)) => Ok(raw.clone()),
            Some(Err(message)) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                message.clone(),
            )),
            None => Err(io::Error::new(io::ErrorKind::NotFound, "not found")),
        }
    }

    fn is_reparse(&self, path: &Path) -> io::Result<Option<bool>> {
        if self.denied.contains(&path_key(path)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "access is denied",
            ));
        }
        Ok(Some(self.links.contains_key(&path_key(path))))
    }

    fn volume_drive(&self, volume: &str) -> Option<PathBuf> {
        self.volumes.get(&volume.to_ascii_lowercase()).cloned()
    }

    fn is_local_drive(&self, path: &Path) -> bool {
        drive_of(path).is_some()
    }

    fn long_path(&self, path: &Path) -> Option<PathBuf> {
        self.long.get(&path_key(path)).cloned()
    }

    fn native_identity(&self, path: &Path) -> io::Result<Option<NativePathIdentity>> {
        Ok(self.identities.get(&path_key(path)).cloned())
    }
}

fn identity(file_id: &str) -> NativePathIdentity {
    NativePathIdentity {
        volume_id: "7".to_string(),
        file_id: file_id.to_string(),
    }
}

/// DI-10: a project added under its short (8.3) name. Junction targets are
/// long, so the link's target must still be seen inside the project, and a
/// junction to the project itself must still hold the whole list.
#[test]
fn a_project_named_with_a_short_name_still_keeps_what_links_point_to() {
    const SHORT: &str = r"C:\Users\SAMPLE~1\proj";
    const LONG: &str = r"C:\Users\sample-person\proj";
    let link = PathBuf::from(format!(r"{SHORT}\node_modules\left-pad"));
    let mut disk = FakeDisk::default().junction(
        PathBuf::from(format!(r"{LONG}\node_modules\left-pad")),
        &format!(r"{LONG}\node_modules\.pnpm\lp"),
    );
    disk.long
        .insert(path_key(Path::new(SHORT)), PathBuf::from(LONG));
    let keeps = LinkTargetKeeps::read_with(
        Path::new(SHORT),
        &kept_links(std::slice::from_ref(&link)),
        &disk,
    );
    assert_eq!(keeps.unread_count(), 0);
    assert_eq!(
        keeps.reason_for(Path::new(&format!(
            r"{SHORT}\node_modules\.pnpm\lp\index.js"
        ))),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(
        keeps.reason_for(Path::new(&format!(
            r"{SHORT}\node_modules\.pnpm\other\x.js"
        ))),
        None
    );

    // A junction to the project itself, written long: the whole list stays.
    let mut disk = FakeDisk::default().junction(PathBuf::from(format!(r"{LONG}\self")), LONG);
    disk.long
        .insert(path_key(Path::new(SHORT)), PathBuf::from(LONG));
    let self_link = PathBuf::from(format!(r"{SHORT}\self"));
    let keeps = LinkTargetKeeps::read_with(Path::new(SHORT), &kept_links(&[self_link]), &disk);
    assert_eq!(keeps.whole_list_links().len(), 1);
    assert_eq!(
        keeps.reason_for(Path::new(&format!(r"{SHORT}\src\a.js"))),
        Some(KeptReason::LinkTarget)
    );
}

/// DI-11: a target spelled with a case pair NTFS treats as one letter but
/// `to_lowercase` keeps apart (final sigma). With one native identity it is
/// inside the project; without one it can't be told, so everything stays.
#[test]
fn a_final_sigma_spelling_is_bound_by_identity_and_fails_closed_without_one() {
    const ROOT_SIGMA: &str = r"C:\Projects\σοφοσ";
    let link = PathBuf::from(format!(r"{ROOT_SIGMA}\lib"));
    let target = r"C:\Projects\ΣΟΦΟΣ\vendor";
    let mut disk = FakeDisk::default().junction(link.clone(), target);
    disk.identities
        .insert(path_key(Path::new(ROOT_SIGMA)), identity("root"));
    disk.identities
        .insert(path_key(Path::new(r"C:\Projects\ΣΟΦΟΣ")), identity("root"));
    let keeps = LinkTargetKeeps::read_with(
        Path::new(ROOT_SIGMA),
        &kept_links(std::slice::from_ref(&link)),
        &disk,
    );
    assert_eq!(keeps.unread_count(), 0);
    assert_eq!(
        keeps.reason_for(Path::new(&format!(r"{ROOT_SIGMA}\vendor\a.js"))),
        Some(KeptReason::LinkTarget)
    );

    // No identity can be read: never "elsewhere" on text alone.
    let disk = FakeDisk::default().junction(link.clone(), target);
    let keeps = LinkTargetKeeps::read_with(Path::new(ROOT_SIGMA), &kept_links(&[link]), &disk);
    assert_eq!(keeps.unread_count(), 1);
    assert_eq!(
        keeps.reason_for(Path::new(&format!(r"{ROOT_SIGMA}\src\a.js"))),
        Some(KeptReason::BesideUnreadLink)
    );
}

/// Two plain names that differ never cost a disk read, whatever else the
/// path holds.
#[test]
fn plain_different_names_are_elsewhere_without_asking_the_disk() {
    assert!(!parts_may_alias(
        r"C:\Users\person\café\a\b.txt",
        r"C:\Users\person\café\vendor"
    ));
    assert!(parts_may_alias(
        r"C:\Users\SAMPLE~1\proj\x",
        r"C:\Users\sample-person\proj"
    ));
    assert!(!parts_may_alias(
        r"C:\Users",
        r"C:\Users\sample-person\proj"
    ));
}

fn kept_links(links: &[PathBuf]) -> Vec<ReviewDeleteKept> {
    links
        .iter()
        .map(|link| ReviewDeleteKept {
            path: link.clone(),
            relative: link.to_string_lossy().to_string(),
            reason: KeptReason::Link,
        })
        .collect()
}

fn keeps(disk: &FakeDisk, links: &[PathBuf]) -> LinkTargetKeeps {
    LinkTargetKeeps::read_with(Path::new(ROOT), &kept_links(links), disk)
}

#[test]
fn pnpm_store_folder_stays_because_links_point_to_it() {
    let store = r"node_modules\.pnpm\left-pad@1.3.0\node_modules\left-pad";
    let links = [
        p(r"node_modules\left-pad"),
        p(r"node_modules\.pnpm\node_modules\left-pad"),
    ];
    let disk = FakeDisk::default()
        .junction(links[0].clone(), &format!(r"{ROOT}\{store}"))
        .junction(links[1].clone(), &format!(r"{ROOT}\{store}"));
    let keeps = keeps(&disk, &links);
    assert_eq!(
        keeps.reason_for(&p(&format!(r"{store}\index.js"))),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(keeps.reason_for(&p(r"node_modules\.modules.yaml")), None);
    // A sibling package nothing points to still goes.
    assert_eq!(
        keeps.reason_for(&p(
            r"node_modules\.pnpm\other@1.0.0\node_modules\other\x.js"
        )),
        None
    );
}

#[test]
fn a_junction_to_a_folder_elsewhere_in_the_project_keeps_that_folder() {
    let link = p(r"src\shared");
    let disk = FakeDisk::default().junction(link.clone(), &format!(r"{ROOT}\vendor\shared"));
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"vendor\shared\util.js")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(
        keeps.reason_for(&p(r"vendor\shared\deep\a.txt")),
        Some(KeptReason::LinkTarget)
    );
    // Component-bounded: a folder whose name only starts the same goes.
    assert_eq!(keeps.reason_for(&p(r"vendor\shared-old\a.txt")), None);
    assert_eq!(keeps.reason_for(&p(r"vendor\other.js")), None);
    // With this synthetic disk no native identity is available, so a
    // case-only spelling remains ambiguous and conservatively stays.
    assert_eq!(
        keeps.reason_for(&p(r"VENDOR\Shared\Util.js")),
        Some(KeptReason::LinkTarget)
    );
}

#[test]
fn a_relative_symbolic_link_is_resolved_from_its_own_folder() {
    let link = p(r"src\lib\current");
    let disk = FakeDisk::default().symlink(link.clone(), r"..\..\releases\v2", true);
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"releases\v2\main.js")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(keeps.reason_for(&p(r"releases\v1\main.js")), None);
    assert_eq!(keeps.reason_for(&p(r"src\lib\v2\main.js")), None);
}

#[test]
fn a_file_symbolic_link_keeps_exactly_that_file() {
    let link = p(r"config.json");
    let disk = FakeDisk::default().symlink(link.clone(), r"conf\real.json", true);
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"conf\real.json")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(keeps.reason_for(&p(r"conf\other.json")), None);
    assert_eq!(keeps.reason_for(&p(r"conf\real.json.bak")), None);
}

#[test]
fn a_target_outside_the_reviewed_folder_keeps_nothing_more() {
    let link = p(r"linked");
    let disk = FakeDisk::default().junction(link.clone(), r"D:\Elsewhere\data");
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert!(keeps.is_empty());
    assert_eq!(keeps.reason_for(&p(r"data\a.txt")), None);
    assert_eq!(keeps.reason_for(&p(r"linked-not\a.txt")), None);
}

#[test]
fn a_dangling_link_keeps_nothing_more() {
    let link = p(r"cache\current");
    let disk = FakeDisk::default().junction(link.clone(), &format!(r"{ROOT}\cache\gone"));
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    // Nothing exists there to delete; the files next to the link still go.
    assert_eq!(keeps.reason_for(&p(r"cache\old.bin")), None);
    let mut kept = kept_links(std::slice::from_ref(&link));
    keeps.mark_unread_links(&mut kept);
    assert_eq!(kept[0].reason, KeptReason::Link);
}

#[test]
fn an_unreadable_link_keeps_the_whole_reviewed_folder_and_is_reported() {
    let link = p(r"pkg\broken");
    let disk = FakeDisk::default().unreadable(link.clone());
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"pkg\a.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
    assert_eq!(
        keeps.reason_for(&p(r"pkg\sub\b.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
    // Its real target could be anywhere in the reviewed folder.
    assert_eq!(
        keeps.reason_for(&p(r"other\c.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
    // Nothing outside the reviewed folder is ever claimed.
    assert_eq!(
        keeps.reason_for(Path::new(r"C:\Projects\other\x.txt")),
        None
    );
    let mut kept = kept_links(std::slice::from_ref(&link));
    keeps.mark_unread_links(&mut kept);
    assert_eq!(kept[0].reason, KeptReason::UnreadLink);
}

#[test]
fn a_link_kind_code_hangar_cant_read_counts_as_unreadable() {
    let link = p(r"pkg\odd");
    let disk = FakeDisk::default();
    // A name-surrogate tag this module doesn't know.
    let mut buffer = Vec::new();
    buffer.extend_from_slice(&0xA000_0099u32.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    assert!(parse_reparse_buffer(&buffer).is_err());
    let disk = FakeDisk {
        links: HashMap::from([(path_key(&link), Err("unknown link kind".to_string()))]),
        ..disk
    };
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"pkg\a.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
}

#[test]
fn a_reparse_point_that_isnt_a_link_keeps_nothing_more() {
    let link = p(r"dedup.bin");
    let disk = FakeDisk::default().raw(link.clone(), RawTarget::NotALink);
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert!(keeps.is_empty());
    assert_eq!(keeps.reason_for(&p(r"a.txt")), None);
}

#[test]
fn a_target_reached_through_another_link_is_resolved_through_it() {
    let first = p(r"a\first");
    let second = p(r"b\second");
    let disk = FakeDisk::default()
        .junction(first.clone(), &format!(r"{ROOT}\b\second\inner"))
        .junction(second.clone(), &format!(r"{ROOT}\real"));
    let keeps = keeps(&disk, &[first, second]);
    assert_eq!(
        keeps.reason_for(&p(r"real\inner\x.txt")),
        Some(KeptReason::LinkTarget)
    );
    // `second` itself points at the whole of `real`.
    assert_eq!(
        keeps.reason_for(&p(r"real\y.txt")),
        Some(KeptReason::LinkTarget)
    );
}

#[test]
fn links_that_point_at_each_other_count_as_unreadable() {
    let first = p(r"a\loop1");
    let second = p(r"b\loop2");
    let disk = FakeDisk::default()
        .junction(first.clone(), &format!(r"{ROOT}\b\loop2"))
        .junction(second.clone(), &format!(r"{ROOT}\a\loop1"));
    let keeps = keeps(&disk, &[first, second]);
    assert_eq!(
        keeps.reason_for(&p(r"a\x.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
    assert_eq!(
        keeps.reason_for(&p(r"b\y.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
}

#[test]
fn an_unplaceable_target_keeps_candidates_outside_the_links_folder() {
    // `\??\GLOBALROOT\...` can't be placed on a drive; its real target may be
    // `lib`, far from the link's own folder.
    let link = p(r"pkg\a\l");
    let disk = FakeDisk::default().raw(
        link.clone(),
        RawTarget::Windows {
            path: r"\??\GLOBALROOT\Device\HarddiskVolume3\Projects\app\lib".to_string(),
            relative: false,
        },
    );
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"lib\index.js")),
        Some(KeptReason::BesideUnreadLink)
    );
}

#[test]
fn a_folder_on_the_way_that_cant_be_read_keeps_the_list() {
    // C:\other\alias could be a junction back into the project, but
    // C:\other\alias can't be read: that is never "missing".
    let link = p(r"tools\current");
    let mut disk = FakeDisk::default().junction(link.clone(), r"C:\other\alias\x");
    disk.denied.insert(path_key(Path::new(r"C:\other\alias")));
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"third_party\x\lib.dll")),
        Some(KeptReason::BesideUnreadLink)
    );
    let mut kept = kept_links(std::slice::from_ref(&link));
    keeps.mark_unread_links(&mut kept);
    assert_eq!(kept[0].reason, KeptReason::UnreadLink);
}

#[test]
fn a_target_above_the_reviewed_folder_keeps_the_whole_list() {
    // `npm link` / `file:.` back to the project that holds the reviewed
    // folder: the link points at a folder holding every candidate.
    let link = p(r"myapp");
    let disk = FakeDisk::default().junction(link.clone(), r"C:\Projects");
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"pkg\a.js")),
        Some(KeptReason::LinkTarget)
    );
    // Same as a link to the reviewed folder itself.
    let same = FakeDisk::default().junction(link.clone(), ROOT);
    let same = LinkTargetKeeps::read_with(Path::new(ROOT), &kept_links(&[link]), &same);
    assert_eq!(
        same.reason_for(&p(r"pkg\a.js")),
        Some(KeptReason::LinkTarget)
    );
    // A sibling of the reviewed folder is not above it.
    let sibling = FakeDisk::default().junction(p(r"x"), r"C:\Projects\app-old");
    let sibling = LinkTargetKeeps::read_with(Path::new(ROOT), &kept_links(&[p(r"x")]), &sibling);
    assert!(sibling.is_empty());
}

#[test]
fn a_link_hold_is_reported_with_where_each_link_points() {
    let to_root = p(r"node_modules\.bin\app");
    let to_above = p(r"node_modules\self");
    let disk = FakeDisk::default()
        .junction(to_root.clone(), ROOT)
        .junction(to_above.clone(), r"C:\Projects");
    let keeps = keeps(&disk, &[to_root.clone(), to_above.clone()]);
    let links = keeps.whole_list_links();
    assert_eq!(links.len(), 2);
    let found = |link: &Path| links.iter().find(|held| held.link == link).unwrap();
    assert_eq!(found(&to_root).levels_above, 0);
    assert_eq!(path_key(&found(&to_root).target), path_key(Path::new(ROOT)));
    assert_eq!(found(&to_above).levels_above, 1);
    assert_eq!(keeps.unread_count(), 0);
    assert!(keeps.link_hold_subject().is_some());
    assert!(!keeps.is_empty());
}

#[test]
fn a_link_hold_is_passed_only_for_its_own_subject_and_the_link_still_stays() {
    let link = p(r"node_modules\.bin\app");
    let inside = p(r"node_modules\alias");
    let disk = FakeDisk::default()
        .junction(link.clone(), r"C:\Projects")
        .junction(inside.clone(), &format!(r"{ROOT}\node_modules\real"));
    let mut keeps = keeps(&disk, &[link.clone(), inside.clone()]);
    let subject = keeps.link_hold_subject().unwrap();
    // Another subject (another folder, another link or another target) passes nothing.
    assert!(!keeps.lift_whole_list("0000"));
    assert_eq!(
        keeps.reason_for(&p(r"node_modules\x\a.js")),
        Some(KeptReason::LinkTarget)
    );
    assert!(keeps.lift_whole_list(&subject));
    assert_eq!(keeps.reason_for(&p(r"node_modules\x\a.js")), None);
    // A target strictly inside the reviewed folder still keeps what it holds.
    assert_eq!(
        keeps.reason_for(&p(r"node_modules\real\b.js")),
        Some(KeptReason::LinkTarget)
    );
    // The links themselves are still reported as links.
    let mut kept = kept_links(&[link, inside]);
    keeps.mark_unread_links(&mut kept);
    assert!(kept.iter().all(|entry| entry.reason == KeptReason::Link));

    // The same links pointing elsewhere make another subject.
    let moved = FakeDisk::default().junction(p(r"node_modules\.bin\app"), ROOT);
    let moved = LinkTargetKeeps::read_with(
        Path::new(ROOT),
        &kept_links(&[p(r"node_modules\.bin\app")]),
        &moved,
    );
    assert_ne!(moved.link_hold_subject().unwrap(), subject);
}

#[test]
fn an_unreadable_link_is_never_passed() {
    let held = p(r"a\up");
    let broken = p(r"b\broken");
    let disk = FakeDisk::default()
        .junction(held.clone(), ROOT)
        .unreadable(broken.clone());
    let mut keeps = keeps(&disk, &[held, broken]);
    assert_eq!(keeps.unread_count(), 1);
    assert_eq!(keeps.link_hold_subject(), None);
    assert!(!keeps.lift_whole_list(""));
    assert_eq!(
        keeps.reason_for(&p(r"c\x.txt")),
        Some(KeptReason::LinkTarget)
    );
    // Only unreadable: nothing to pass either.
    let only = FakeDisk::default().unreadable(p(r"b\broken"));
    let only = LinkTargetKeeps::read_with(Path::new(ROOT), &kept_links(&[p(r"b\broken")]), &only);
    assert!(only.whole_list_links().is_empty());
    assert_eq!(only.link_hold_subject(), None);
}

#[test]
fn a_target_through_a_junction_outside_the_project_is_recognised() {
    let link = p(r"tools\current");
    // D:\alias is a junction back into the project.
    let disk = FakeDisk::default()
        .junction(link.clone(), r"D:\alias\sdk")
        .junction(PathBuf::from(r"D:\alias"), &format!(r"{ROOT}\third_party"));
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"third_party\sdk\lib.dll")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(keeps.reason_for(&p(r"third_party\other\lib.dll")), None);
}

#[test]
fn folders_above_the_reviewed_folder_are_never_resolved() {
    let link = p(r"src\shared");
    // Even if a folder above the project were a link, the scan named every
    // candidate through it, so targets are compared the same way.
    let disk = FakeDisk::default()
        .junction(link.clone(), &format!(r"{ROOT}\vendor\shared"))
        .junction(PathBuf::from(r"C:\Projects"), r"E:\RealProjects");
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"vendor\shared\a.js")),
        Some(KeptReason::LinkTarget)
    );
    assert!(!disk
        .reads
        .borrow()
        .iter()
        .any(|read| read == &path_key(Path::new(r"C:\Projects"))));
}

#[test]
fn a_volume_guid_target_is_placed_on_its_drive() {
    let link = p(r"mounted");
    let volume = r"\\?\Volume{0b1e2c3d-0000-0000-0000-000000000001}\";
    let mut disk = FakeDisk::default().raw(
        link.clone(),
        RawTarget::Windows {
            path: r"\??\Volume{0b1e2c3d-0000-0000-0000-000000000001}\Projects\app\data".to_string(),
            relative: false,
        },
    );
    disk.volumes
        .insert(volume.to_ascii_lowercase(), PathBuf::from(r"C:\"));
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"data\a.bin")),
        Some(KeptReason::LinkTarget)
    );
    // A volume with no drive letter can't be placed: its folder stays.
    let other = FakeDisk::default().raw(
        link.clone(),
        RawTarget::Windows {
            path: r"\??\Volume{ffffffff-0000-0000-0000-000000000009}\x".to_string(),
            relative: false,
        },
    );
    let keeps = LinkTargetKeeps::read_with(Path::new(ROOT), &kept_links(&[link]), &other);
    assert_eq!(
        keeps.reason_for(&p(r"a.txt")),
        Some(KeptReason::BesideUnreadLink)
    );
}

#[test]
fn wsl_symbolic_links_are_understood() {
    let relative = p(r"web\assets");
    let absolute = p(r"api\static");
    let inside_wsl = p(r"api\home");
    let disk = FakeDisk::default()
        .raw(
            relative.clone(),
            RawTarget::Posix("../shared/assets".to_string()),
        )
        .raw(
            absolute.clone(),
            RawTarget::Posix("/mnt/c/Projects/app/public".to_string()),
        )
        .raw(inside_wsl.clone(), RawTarget::Posix("/home/me".to_string()));
    let keeps = keeps(&disk, &[relative, absolute, inside_wsl]);
    assert_eq!(
        keeps.reason_for(&p(r"shared\assets\logo.png")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(
        keeps.reason_for(&p(r"public\index.html")),
        Some(KeptReason::LinkTarget)
    );
    assert_eq!(keeps.reason_for(&p(r"api\other.js")), None);
}

#[test]
fn a_rooted_relative_symbolic_link_stays_on_the_links_drive() {
    let link = p(r"docs\guide");
    let disk = FakeDisk::default().symlink(link.clone(), r"\Projects\app\manual", true);
    let keeps = keeps(&disk, std::slice::from_ref(&link));
    assert_eq!(
        keeps.reason_for(&p(r"manual\index.md")),
        Some(KeptReason::LinkTarget)
    );
}

// ---- The reparse data itself ------------------------------------------------

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn mount_point_buffer(substitute: &str, print: &str) -> Vec<u8> {
    let substitute = utf16(substitute);
    let print = utf16(print);
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&(substitute.len() as u16).to_le_bytes());
    data.extend_from_slice(&((substitute.len() + 2) as u16).to_le_bytes());
    data.extend_from_slice(&(print.len() as u16).to_le_bytes());
    data.extend_from_slice(&substitute);
    data.extend_from_slice(&[0, 0]);
    data.extend_from_slice(&print);
    data.extend_from_slice(&[0, 0]);
    let mut buffer = Vec::new();
    buffer.extend_from_slice(&0xA000_0003u32.to_le_bytes());
    buffer.extend_from_slice(&(data.len() as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&data);
    buffer
}

fn symlink_buffer(substitute: &str, print: &str, relative: bool) -> Vec<u8> {
    let substitute = utf16(substitute);
    let print = utf16(print);
    let mut data = Vec::new();
    data.extend_from_slice(&(print.len() as u16).to_le_bytes());
    data.extend_from_slice(&(substitute.len() as u16).to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&(print.len() as u16).to_le_bytes());
    data.extend_from_slice(&u32::from(relative).to_le_bytes());
    data.extend_from_slice(&print);
    data.extend_from_slice(&substitute);
    let mut buffer = Vec::new();
    buffer.extend_from_slice(&0xA000_000Cu32.to_le_bytes());
    buffer.extend_from_slice(&(data.len() as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&data);
    buffer
}

#[test]
fn parses_junction_and_symbolic_link_data() {
    assert_eq!(
        parse_reparse_buffer(&mount_point_buffer(r"\??\C:\x\y", r"C:\x\y")).unwrap(),
        RawTarget::Windows {
            path: r"\??\C:\x\y".to_string(),
            relative: false
        }
    );
    assert_eq!(
        parse_reparse_buffer(&symlink_buffer(r"..\b", r"..\b", true)).unwrap(),
        RawTarget::Windows {
            path: r"..\b".to_string(),
            relative: true
        }
    );
    assert_eq!(
        parse_reparse_buffer(&symlink_buffer(r"\??\D:\t", r"D:\t", false)).unwrap(),
        RawTarget::Windows {
            path: r"\??\D:\t".to_string(),
            relative: false
        }
    );
    // An empty substitute name falls back to the print name.
    assert_eq!(
        parse_reparse_buffer(&mount_point_buffer("", r"C:\p")).unwrap(),
        RawTarget::Windows {
            path: r"C:\p".to_string(),
            relative: false
        }
    );
}

#[test]
fn parses_wsl_links_and_refuses_malformed_data() {
    let mut buffer = Vec::new();
    let target = b"../shared";
    buffer.extend_from_slice(&0xA000_001Du32.to_le_bytes());
    buffer.extend_from_slice(&((4 + target.len()) as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&2u32.to_le_bytes());
    buffer.extend_from_slice(target);
    assert_eq!(
        parse_reparse_buffer(&buffer).unwrap(),
        RawTarget::Posix("../shared".to_string())
    );

    // Offsets pointing outside the data are refused, never read past.
    let mut broken = mount_point_buffer(r"\??\C:\x", r"C:\x");
    broken[10] = 0xFF;
    assert!(parse_reparse_buffer(&broken).is_err());
    assert!(parse_reparse_buffer(&[1, 2, 3]).is_err());
    // A cloud placeholder or deduplicated file isn't a link.
    let mut cloud = Vec::new();
    cloud.extend_from_slice(&0x9000_001Au32.to_le_bytes());
    cloud.extend_from_slice(&0u16.to_le_bytes());
    cloud.extend_from_slice(&0u16.to_le_bytes());
    assert_eq!(parse_reparse_buffer(&cloud).unwrap(), RawTarget::NotALink);
}

#[test]
fn normalizes_without_going_above_the_drive() {
    assert_eq!(
        normalize(Path::new(r"C:\a\b\..\..\..\c\.\d")),
        PathBuf::from(r"C:\c\d")
    );
    assert_eq!(
        nt_to_win32(r"\??\UNC\server\share\x", &FakeDisk::default()).unwrap(),
        PathBuf::from(r"\\server\share\x")
    );
}

#[test]
fn authority_keys_preserve_case_distinct_components() {
    assert_ne!(
        path_key(Path::new(r"C:\Projects\Alias\target")),
        path_key(Path::new(r"c:\Projects\alias\target"))
    );
    assert_eq!(
        path_key(Path::new(r"c:/Projects/Alias/target")),
        path_key(Path::new(r"C:\Projects\Alias\target"))
    );
}

/// BV-11: a short-name or non-ASCII spelling with an identity that couldn't be read
/// is never called "elsewhere": it is Ambiguous (the side that keeps more). Two read
/// identities still decide.
#[test]
fn an_unusual_spelling_without_an_identity_is_ambiguous() {
    let identity = |file: &str| {
        Some(NativePathIdentity {
            volume_id: "1".to_string(),
            file_id: file.to_string(),
        })
    };
    let authority = |key: &str, identity: Option<NativePathIdentity>| PathAuthority {
        key: key.to_string(),
        identity,
    };
    for (short, other) in [
        (r"C:\PROGRA~1\app", r"C:\Program Files\app"),
        (r"C:\Projets\été", r"C:\Projets\ete"),
    ] {
        assert!(matches!(
            same_authority(&authority(short, None), &authority(other, identity("7"))),
            AuthorityMatch::Ambiguous
        ));
        assert!(matches!(
            same_authority(&authority(short, identity("7")), &authority(other, None)),
            AuthorityMatch::Ambiguous
        ));
        assert!(matches!(
            same_authority(
                &authority(short, identity("7")),
                &authority(other, identity("7"))
            ),
            AuthorityMatch::Yes
        ));
        assert!(matches!(
            same_authority(
                &authority(short, identity("7")),
                &authority(other, identity("8"))
            ),
            AuthorityMatch::No
        ));
    }
    // Two plain spellings that can't be the same stay "elsewhere" without any read.
    assert!(matches!(
        same_authority(
            &authority(r"C:\a\b", None),
            &authority(r"C:\vendor\b", None)
        ),
        AuthorityMatch::No
    ));
}

/// DV-9: inside a root whose identity couldn't be read, a short-name or non-ASCII
/// spelling that may name the root's folders is never called "elsewhere". Plain
/// spellings that differ, or a shorter path, stay "elsewhere" without any read.
#[test]
fn inside_a_root_without_an_identity_an_unusual_spelling_is_ambiguous() {
    let disk = FakeDisk::default();
    let authority = |key: &str| PathAuthority {
        key: key.to_string(),
        identity: None,
    };
    for (path, root) in [
        (r"C:\PROGRA~1\app\lib", r"C:\Program Files\app"),
        (r"C:\Projets\été\lib", r"C:\Projets\ete"),
    ] {
        assert!(
            matches!(
                at_or_inside_authority(&authority(path), &authority(root), &disk),
                AuthorityMatch::Ambiguous
            ),
            "{path} in {root}"
        );
    }
    for (path, root) in [
        (r"C:\vendor\lib", r"C:\Projects\app"),
        (r"C:\Projets", r"C:\Projets\été"),
    ] {
        assert!(
            matches!(
                at_or_inside_authority(&authority(path), &authority(root), &disk),
                AuthorityMatch::No
            ),
            "{path} in {root}"
        );
    }
    assert!(disk.reads.borrow().is_empty());
}

/// DV-9 / EV-4, the path's side: the root's identity is known, but the matching part
/// of a short-name or non-ASCII path can't be identified. Nothing proves "elsewhere",
/// so it is Ambiguous (kept), never No. Once both are read they decide.
#[test]
fn a_path_whose_part_has_no_identity_is_ambiguous_inside_a_known_root() {
    let root_identity = identity("root");
    for (path, root) in [
        (r"C:\PROGRA~1\app\lib", r"C:\Program Files\app"),
        (r"C:\Projets\été\lib", r"C:\Projets\ete"),
    ] {
        let root_authority = PathAuthority {
            key: path_key(Path::new(root)),
            identity: Some(root_identity.clone()),
        };
        let path_authority = PathAuthority {
            key: path_key(Path::new(path)),
            identity: None,
        };
        let prefix = Path::new(path).parent().unwrap();
        let unknown = FakeDisk::default();
        assert_eq!(
            at_or_inside_authority(&path_authority, &root_authority, &unknown),
            AuthorityMatch::Ambiguous,
            "{path} in {root}"
        );
        let mut same = FakeDisk::default();
        same.identities
            .insert(path_key(prefix), root_identity.clone());
        assert_eq!(
            at_or_inside_authority(&path_authority, &root_authority, &same),
            AuthorityMatch::Yes,
            "{path} in {root}"
        );
        let mut other = FakeDisk::default();
        other.identities.insert(path_key(prefix), identity("other"));
        assert_eq!(
            at_or_inside_authority(&path_authority, &root_authority, &other),
            AuthorityMatch::No,
            "{path} in {root}"
        );
    }
}

// ---- The real disk -------------------------------------------------------------

#[cfg(windows)]
mod on_disk {
    use super::*;
    use std::fs;

    fn junction(link: &Path, target: &Path) {
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J {}", link.display());
    }

    fn enable_case_sensitive(path: &Path) -> bool {
        std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(path)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn case_sensitive_alias_links_keep_their_distinct_native_targets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("reviewed");
        fs::create_dir(&root).unwrap();
        if !enable_case_sensitive(&root) {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper_target = root.join("upper-target");
        let lower_target = root.join("lower-target");
        fs::create_dir(&upper_target).unwrap();
        fs::create_dir(&lower_target).unwrap();
        fs::write(upper_target.join("upper.txt"), b"upper").unwrap();
        fs::write(lower_target.join("lower.txt"), b"lower").unwrap();

        let upper_link = root.join("Alias");
        let lower_link = root.join("alias");
        junction(&upper_link, &upper_target);
        junction(&lower_link, &lower_target);
        let upper_id = NativeReader.native_identity(&upper_link).unwrap().unwrap();
        let lower_id = NativeReader.native_identity(&lower_link).unwrap().unwrap();
        assert_ne!(upper_id, lower_id, "the test requires two native links");

        let keeps = LinkTargetKeeps::read(
            &root,
            &kept_links(&[upper_link.clone(), lower_link.clone()]),
        );
        assert_eq!(keeps.unread_count(), 0);
        assert_eq!(
            keeps.reason_for(&upper_target.join("upper.txt")),
            Some(KeptReason::LinkTarget)
        );
        assert_eq!(
            keeps.reason_for(&lower_target.join("lower.txt")),
            Some(KeptReason::LinkTarget)
        );

        fs::remove_dir(&upper_link).unwrap();
        fs::remove_dir(&lower_link).unwrap();
    }

    #[test]
    fn reads_a_junction_target_without_following_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real");
        fs::create_dir_all(&target).unwrap();
        let link = dir.path().join("link");
        junction(&link, &target);
        match NativeReader.read(&link).unwrap() {
            RawTarget::Windows { path, relative } => {
                assert!(!relative);
                assert_eq!(
                    path_key(&nt_to_win32(&path, &NativeReader).unwrap()),
                    path_key(&target)
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(NativeReader.is_reparse(&link).unwrap(), Some(true));
        assert_eq!(NativeReader.is_reparse(&target).unwrap(), Some(false));
        assert_eq!(
            NativeReader
                .is_reparse(&dir.path().join("gone").join("x"))
                .unwrap(),
            None
        );
        // A plain folder has no reparse data.
        assert!(NativeReader.read(&target).is_err());
        fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn a_real_junction_back_to_the_reviewed_folder_holds_the_list_until_passed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("node_modules");
        fs::create_dir_all(root.join(".bin")).unwrap();
        let link = root.join(".bin").join("app");
        junction(&link, dir.path());
        let mut keeps = LinkTargetKeeps::read(&root, &kept_links(std::slice::from_ref(&link)));
        assert_eq!(keeps.whole_list_links().len(), 1);
        assert_eq!(keeps.whole_list_links()[0].levels_above, 1);
        let file = root.join("pkg").join("index.js");
        assert_eq!(keeps.reason_for(&file), Some(KeptReason::LinkTarget));
        let subject = keeps.link_hold_subject().unwrap();
        assert!(keeps.lift_whole_list(&subject));
        assert_eq!(keeps.reason_for(&file), None);
        fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn reads_a_relative_symbolic_link_when_windows_allows_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a")).unwrap();
        fs::create_dir_all(dir.path().join("b").join("c")).unwrap();
        let link = dir.path().join("a").join("link");
        if let Err(error) = std::os::windows::fs::symlink_dir(Path::new(r"..\b\c"), &link) {
            // Creating symbolic links needs Developer Mode or elevation.
            eprintln!("skipped: {error}");
            return;
        }
        assert_eq!(
            NativeReader.read(&link).unwrap(),
            RawTarget::Windows {
                path: r"..\b\c".to_string(),
                relative: true
            }
        );
        let keeps = LinkTargetKeeps::read(dir.path(), &kept_links(std::slice::from_ref(&link)));
        assert_eq!(
            keeps.reason_for(&dir.path().join("b").join("c").join("x.txt")),
            Some(KeptReason::LinkTarget)
        );
        fs::remove_dir(&link).unwrap();
    }
}
