//! Native ownership of renderer-supplied filesystem paths.
//!
//! A compromised webview may name a path, but it cannot make that path
//! readable, scannable or registrable.  Authority comes either from the
//! process' one-shot Explorer/command-line inbox or from an exact Windows
//! confirmation.  Every use re-pins the requested object, and folder grants
//! re-pin their scope root, so stale names and replacement races fail closed.

use hangar_api::{LocalPathAuthorizationFacts, PinnedLocalUserPath};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a Yes for one exact file or destination stays usable. A Yes to browse a folder
/// lasts while Code Hangar stays open; it is still re-pinned on
/// every use, so a swapped or renamed folder asks again.
const PATH_AUTH_TTL: Duration = Duration::from_secs(15 * 60);
/// At most this many folder-browse permissions are kept; the oldest goes first.
const BROWSE_GRANTS_MAX: usize = 200;
/// How long a folder Code Hangar itself found stays addable without a Windows question.
const DISCOVERED_TTL: Duration = Duration::from_secs(30 * 60);
/// At most this many found folders are remembered per discovery kind.
const DISCOVERED_MAX: usize = 1000;

/// Which discovery produced a set of found project folders. Each kind keeps only its latest
/// completed run, so a background re-read of the AI apps' lists cannot erase what a folder
/// search just found (and the other way round).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryRunKind {
    /// Find all my projects: the AI apps' own lists and sessions.
    AppsAndSessions,
    /// Search a folder or drive for projects.
    FolderSearch,
}

#[derive(Debug, Clone)]
struct DiscoveredRun {
    kind: DiscoveryRunKind,
    facts: Vec<LocalPathAuthorizationFacts>,
    issued_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathCapability {
    ViewExact,
    BrowseTree,
    RegisterProject,
    InvestigateTree,
    /// Used by the model-pack import command, which exists only in `local_intelligence`.
    #[cfg(feature = "local_intelligence")]
    ImportFile,
    /// Used by every command that writes a file the person chose a place for: the backup, move
    /// and restore destinations, and the report and receipt exports, which also exist in the
    /// strict core build.
    WriteDestination,
}

impl PathCapability {
    /// What the person is being asked to allow, as one plain action. It is read inside
    /// "Allow Code Hangar to …?", so it must never carry a second clause: a question like
    /// "inspect this folder without adding it permanently" leaves No meaning either "don't look"
    /// or "look but add it", which is exactly the confusion the dialog must not create. What Yes
    /// does *not* do belongs in the dialog's own line, not in the question.
    pub fn label(self) -> &'static str {
        match self {
            Self::ViewExact => "read this local file or folder",
            Self::BrowseTree => "browse supported local files in this folder",
            Self::RegisterProject => "add and scan this folder as a project",
            Self::InvestigateTree => "look inside this folder",
            #[cfg(feature = "local_intelligence")]
            Self::ImportFile => "import this exact local file",
            Self::WriteDestination => "put the files you chose into this folder",
        }
    }
}

#[derive(Debug, Clone)]
struct PathGrant {
    facts: LocalPathAuthorizationFacts,
    capability: PathCapability,
    issued_at: Instant,
}

#[derive(Clone, Default)]
pub struct NativePathAuthorizations {
    grants: Arc<Mutex<Vec<PathGrant>>>,
    /// Project folders the backend's own discovery returned, pinned by object identity. They
    /// vouch for RegisterProject only; a renderer-named path outside them still asks Windows.
    discovered: Arc<Mutex<Vec<DiscoveredRun>>>,
}

/// Keeps both the requested object and, for a descendant use, the authorized
/// folder root pinned until the path-based backend operation returns.
pub struct AuthorizedLocalPath {
    requested: PinnedLocalUserPath,
    _scope: Option<PinnedLocalUserPath>,
    _ancestry: Vec<PinnedLocalUserPath>,
}

impl AuthorizedLocalPath {
    pub fn facts(&self) -> &LocalPathAuthorizationFacts {
        self.requested.facts()
    }

    pub fn verify(&self) -> Result<(), String> {
        self.requested.verify()?;
        if let Some(scope) = &self._scope {
            scope.verify()?;
        }
        for ancestor in &self._ancestry {
            ancestor.verify()?;
        }
        Ok(())
    }

    pub fn is_directory(&self) -> bool {
        self.requested.is_directory()
    }

    #[cfg(feature = "mutation")]
    pub fn content_blake3(&self, max_bytes: u64) -> Result<String, String> {
        self.requested.content_blake3(max_bytes)
    }
}

impl NativePathAuthorizations {
    /// Explorer/file-association paths are delivered through a DPAPI-protected,
    /// one-shot native inbox.  Register only paths that can be pinned now; an
    /// invalid entry is still returned to the UI so its ordinary error remains
    /// visible, but it carries no authority.
    pub fn trust_shell_paths(&self, paths: &[String]) {
        for path in paths {
            let Ok(pin) = hangar_api::pin_local_user_path(path) else {
                continue;
            };
            let capability = if pin.is_directory() {
                PathCapability::BrowseTree
            } else {
                PathCapability::ViewExact
            };
            let _ = self.insert(pin.facts().clone(), capability);
        }
    }

    pub fn authorize_exact_or_prompt(
        &self,
        path: &str,
        capability: PathCapability,
        confirm: impl FnOnce(&LocalPathAuthorizationFacts, PathCapability) -> Result<bool, String>,
    ) -> Result<AuthorizedLocalPath, String> {
        let requested = hangar_api::pin_local_user_path(path)?;
        let facts = requested.facts().clone();
        if self.exact_grant(&facts, capability)? {
            return Ok(AuthorizedLocalPath {
                requested,
                _scope: None,
                _ancestry: Vec::new(),
            });
        }
        if capability == PathCapability::ViewExact {
            if let Some((scope, ancestry)) = self.authorized_browse_scope(&requested)? {
                return Ok(AuthorizedLocalPath {
                    requested,
                    _scope: Some(scope),
                    _ancestry: ancestry,
                });
            }
        }
        if !confirm(&facts, capability)? {
            return Err("Cancelled in Windows. The local path was not opened or added.".into());
        }
        requested.verify()?;
        self.insert(facts, capability)?;
        Ok(AuthorizedLocalPath {
            requested,
            _scope: None,
            _ancestry: Vec::new(),
        })
    }

    /// A conversation file inside one of the AI apps' own session stores. Those stores are the
    /// read surface Code Hangar declares (the person chose to find AI conversations there), the
    /// backend has already refused anything outside them, and reading one is the app's everyday
    /// job: a Windows question per conversation would ask the person to approve, one file at a
    /// time, what they already asked for. No grant is recorded and nothing is remembered; the
    /// object is still pinned and re-verified, so a replaced or swapped file fails closed.
    pub fn authorize_session_store_file(&self, path: &str) -> Result<AuthorizedLocalPath, String> {
        // A conversation going on right now is open for writing in its app: it is
        // pinned with writers allowed, and still can't be renamed or replaced.
        let requested = hangar_api::pin_session_store_file(path)?;
        if requested.is_directory() {
            return Err("This conversation reference is a folder, not a file.".into());
        }
        requested.verify()?;
        Ok(AuthorizedLocalPath {
            requested,
            _scope: None,
            _ancestry: Vec::new(),
        })
    }

    pub fn authorize_folder_or_prompt(
        &self,
        path: &str,
        capability: PathCapability,
        confirm: impl FnOnce(&LocalPathAuthorizationFacts, PathCapability) -> Result<bool, String>,
    ) -> Result<AuthorizedLocalPath, String> {
        // Folder authorization is only ever asked for these capabilities.
        if !matches!(
            capability,
            PathCapability::BrowseTree
                | PathCapability::RegisterProject
                | PathCapability::InvestigateTree
                | PathCapability::WriteDestination
        ) {
            return Err("Code Hangar refused an invalid folder authorization request.".into());
        }
        let requested = hangar_api::pin_local_user_path(path)?;
        if !requested.is_directory() {
            return Err("Choose a local folder for this action.".into());
        }
        let facts = requested.facts().clone();
        if self.exact_grant(&facts, capability)?
            || (capability == PathCapability::RegisterProject && self.discovered_grant(&facts)?)
        {
            return Ok(AuthorizedLocalPath {
                requested,
                _scope: None,
                _ancestry: Vec::new(),
            });
        }
        if !confirm(&facts, capability)? {
            return Err("Cancelled in Windows. The local folder was not opened or added.".into());
        }
        requested.verify()?;
        self.insert(facts, capability)?;
        Ok(AuthorizedLocalPath {
            requested,
            _scope: None,
            _ancestry: Vec::new(),
        })
    }

    /// Records the project folders a completed discovery of `kind` returned, replacing that
    /// kind's previous run. Each folder is pinned now and remembered by its object identity, so
    /// adding it later (automatically, or by the person's Add click) needs no Windows question,
    /// while a folder swapped in under the same name in the meantime still asks. Paths that
    /// cannot be pinned as a local folder are skipped. Returns how many were recorded.
    pub fn vouch_for_discovered_projects<'a>(
        &self,
        kind: DiscoveryRunKind,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> usize {
        let mut facts: Vec<LocalPathAuthorizationFacts> = Vec::new();
        for path in paths {
            if facts.len() >= DISCOVERED_MAX {
                break;
            }
            let Ok(pin) = hangar_api::pin_local_user_path(path) else {
                continue;
            };
            if !pin.is_directory() || pin.verify().is_err() {
                continue;
            }
            facts.push(pin.facts().clone());
        }
        let recorded = facts.len();
        let Ok(mut runs) = self.discovered.lock() else {
            return 0;
        };
        runs.retain(|run| run.kind != kind && run.issued_at.elapsed() <= DISCOVERED_TTL);
        if recorded > 0 {
            runs.push(DiscoveredRun {
                kind,
                facts,
                issued_at: Instant::now(),
            });
        }
        recorded
    }

    /// Forgets what a discovery of `kind` found, e.g. when a newer run of it was stopped.
    pub fn clear_discovered_projects(&self, kind: DiscoveryRunKind) {
        if let Ok(mut runs) = self.discovered.lock() {
            runs.retain(|run| run.kind != kind);
        }
    }

    fn discovered_grant(&self, facts: &LocalPathAuthorizationFacts) -> Result<bool, String> {
        let mut runs = self
            .discovered
            .lock()
            .map_err(|_| "Local path authorization state is unavailable.".to_string())?;
        runs.retain(|run| run.issued_at.elapsed() <= DISCOVERED_TTL);
        Ok(runs.iter().any(|run| {
            run.facts
                .iter()
                .any(|found| same_object_facts(found, facts))
        }))
    }

    fn exact_grant(
        &self,
        facts: &LocalPathAuthorizationFacts,
        capability: PathCapability,
    ) -> Result<bool, String> {
        let mut grants = self
            .grants
            .lock()
            .map_err(|_| "Local path authorization state is unavailable.".to_string())?;
        prune(&mut grants);
        Ok(grants
            .iter()
            .any(|grant| grant.capability == capability && same_object_facts(&grant.facts, facts)))
    }

    fn authorized_browse_scope(
        &self,
        requested: &PinnedLocalUserPath,
    ) -> Result<Option<(PinnedLocalUserPath, Vec<PinnedLocalUserPath>)>, String> {
        let candidates = {
            let mut grants = self
                .grants
                .lock()
                .map_err(|_| "Local path authorization state is unavailable.".to_string())?;
            prune(&mut grants);
            grants
                .iter()
                .filter(|grant| grant.capability == PathCapability::BrowseTree)
                .cloned()
                .collect::<Vec<_>>()
        };
        for grant in candidates {
            let Ok(scope) = hangar_api::pin_local_user_path(&grant.facts.path) else {
                continue;
            };
            if !scope.is_directory() || !same_object_facts(scope.facts(), &grant.facts) {
                continue;
            }
            if let Some(ancestry) = hangar_api::pin_local_ancestry_to_scope(requested, &scope)? {
                return Ok(Some((scope, ancestry)));
            }
        }
        Ok(None)
    }

    fn insert(
        &self,
        facts: LocalPathAuthorizationFacts,
        capability: PathCapability,
    ) -> Result<(), String> {
        let mut grants = self
            .grants
            .lock()
            .map_err(|_| "Local path authorization state is unavailable.".to_string())?;
        prune(&mut grants);
        grants.retain(|grant| {
            !(grant.capability == capability && same_object_facts(&grant.facts, &facts))
        });
        grants.push(PathGrant {
            facts,
            capability,
            issued_at: Instant::now(),
        });
        Ok(())
    }
}

fn prune(grants: &mut Vec<PathGrant>) {
    grants.retain(|grant| {
        grant.capability == PathCapability::BrowseTree || grant.issued_at.elapsed() <= PATH_AUTH_TTL
    });
    let browse = grants
        .iter()
        .filter(|grant| grant.capability == PathCapability::BrowseTree)
        .count();
    let mut excess = browse.saturating_sub(BROWSE_GRANTS_MAX);
    grants.retain(|grant| {
        if excess > 0 && grant.capability == PathCapability::BrowseTree {
            excess -= 1;
            false
        } else {
            true
        }
    });
}

fn same_object_facts(
    left: &LocalPathAuthorizationFacts,
    right: &LocalPathAuthorizationFacts,
) -> bool {
    left.kind == right.kind
        && left.volume_id == right.volume_id
        && left.inode_key == right.inode_key
        && left.size_bytes == right.size_bytes
        && left.readonly == right.readonly
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn every_asked_action_is_one_action_and_none_reads_as_a_second_choice() {
        // The label is read inside "Allow Code Hangar to …?", so a label carrying a contrasting
        // clause leaves No ambiguous: "inspect this folder without adding it permanently" could
        // mean "don't look" or "look but add it". A compound action is fine ("add and scan" is one
        // act with two verbs); what must never appear is a second, contrasting choice or a
        // negation, so Yes and No cannot be mixed up.
        let capabilities = [
            PathCapability::ViewExact,
            PathCapability::BrowseTree,
            PathCapability::RegisterProject,
            PathCapability::InvestigateTree,
            #[cfg(feature = "local_intelligence")]
            PathCapability::ImportFile,
            #[cfg(feature = "mutation")]
            PathCapability::WriteDestination,
        ];
        for capability in capabilities {
            let label = capability.label();
            assert!(
                !label.is_empty(),
                "{capability:?} must say what it asks for"
            );
            for forbidden in [
                " without ",
                " but ",
                " instead ",
                " not ",
                "permanently",
                "?",
            ] {
                assert!(
                    !label.contains(forbidden),
                    "{capability:?} reads \"{label}\", which offers a second, contrasting choice"
                );
            }
        }
        // The one that caused the confusion, pinned by its new words.
        assert_eq!(
            PathCapability::InvestigateTree.label(),
            "look inside this folder"
        );
    }

    #[test]
    fn a_session_store_file_is_pinned_and_verified_but_never_asked_about() {
        let temp = tempfile::tempdir().unwrap();
        let transcript = temp.path().join("session.jsonl");
        std::fs::write(&transcript, b"{\"type\":\"user\"}\n").unwrap();

        let grants = NativePathAuthorizations::default();
        let authorized = grants
            .authorize_session_store_file(&transcript.to_string_lossy())
            .unwrap();
        authorized.verify().unwrap();
        assert!(!authorized.is_directory());
        // Nothing is remembered: a later exact-view request for the same file would still ask.
        let prompted = Cell::new(false);
        let _ = grants.authorize_exact_or_prompt(
            &transcript.to_string_lossy(),
            PathCapability::ViewExact,
            |_, _| {
                prompted.set(true);
                Ok(false)
            },
        );
        assert!(prompted.get());
        // A folder is not a conversation file.
        assert!(grants
            .authorize_session_store_file(&temp.path().to_string_lossy())
            .is_err());
        // A missing file fails closed before any pin exists.
        assert!(grants
            .authorize_session_store_file(&temp.path().join("gone.jsonl").to_string_lossy())
            .is_err());
    }

    fn add_asks(grants: &NativePathAuthorizations, path: &std::path::Path) -> bool {
        let prompted = Cell::new(false);
        let _ = grants.authorize_folder_or_prompt(
            &path.to_string_lossy(),
            PathCapability::RegisterProject,
            |_, _| {
                prompted.set(true);
                Ok(false)
            },
        );
        prompted.get()
    }

    #[test]
    fn a_folder_discovery_found_is_added_without_a_windows_question() {
        let temp = tempfile::tempdir().unwrap();
        let found = temp.path().join("found-project");
        let other = temp.path().join("never-found");
        std::fs::create_dir(&found).unwrap();
        std::fs::create_dir(&other).unwrap();

        let grants = NativePathAuthorizations::default();
        let found_text = found.to_string_lossy().to_string();
        assert_eq!(
            grants.vouch_for_discovered_projects(
                DiscoveryRunKind::AppsAndSessions,
                [found_text.as_str()]
            ),
            1
        );
        let prompted = Cell::new(false);
        let authorized = grants
            .authorize_folder_or_prompt(&found_text, PathCapability::RegisterProject, |_, _| {
                prompted.set(true);
                Ok(false)
            })
            .unwrap();
        assert!(!prompted.get());
        authorized.verify().unwrap();

        // A path the renderer names that discovery never returned still asks.
        assert!(add_asks(&grants, &other));
        // Being found vouches for adding only, never for any other capability.
        let prompted = Cell::new(false);
        let _ = grants.authorize_folder_or_prompt(
            &found_text,
            PathCapability::InvestigateTree,
            |_, _| {
                prompted.set(true);
                Ok(false)
            },
        );
        assert!(prompted.get());
    }

    #[test]
    fn a_found_folder_swapped_under_the_same_name_still_asks() {
        let temp = tempfile::tempdir().unwrap();
        let found = temp.path().join("gemini_htn");
        std::fs::create_dir(&found).unwrap();
        let grants = NativePathAuthorizations::default();
        let found_text = found.to_string_lossy().to_string();
        grants.vouch_for_discovered_projects(DiscoveryRunKind::FolderSearch, [found_text.as_str()]);

        std::fs::rename(&found, temp.path().join("moved-away")).unwrap();
        std::fs::create_dir(&found).unwrap();
        assert!(add_asks(&grants, &found));
    }

    #[test]
    fn found_folders_are_replaced_by_the_next_run_of_their_kind_and_expire() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        let searched = temp.path().join("searched");
        for dir in [&first, &second, &searched] {
            std::fs::create_dir(dir).unwrap();
        }
        let text = |path: &std::path::Path| path.to_string_lossy().to_string();
        let grants = NativePathAuthorizations::default();
        grants.vouch_for_discovered_projects(
            DiscoveryRunKind::AppsAndSessions,
            [text(&first).as_str()],
        );
        grants.vouch_for_discovered_projects(
            DiscoveryRunKind::FolderSearch,
            [text(&searched).as_str()],
        );
        grants.vouch_for_discovered_projects(
            DiscoveryRunKind::AppsAndSessions,
            [text(&second).as_str()],
        );
        // The newer apps run replaced the older one; the folder search is a separate kind.
        assert!(add_asks(&grants, &first));
        assert!(!add_asks(&grants, &second));
        assert!(!add_asks(&grants, &searched));

        // A stopped run forgets its kind.
        grants.clear_discovered_projects(DiscoveryRunKind::FolderSearch);
        assert!(add_asks(&grants, &searched));

        // Past the time limit nothing found earlier is vouched for.
        {
            let mut runs = grants.discovered.lock().unwrap();
            for run in runs.iter_mut() {
                run.issued_at = Instant::now()
                    .checked_sub(DISCOVERED_TTL + Duration::from_secs(1))
                    .unwrap();
            }
        }
        assert!(add_asks(&grants, &second));
        assert!(grants.discovered.lock().unwrap().is_empty());
    }

    #[test]
    fn a_file_or_missing_path_is_never_vouched_for() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        std::fs::write(&file, b"x").unwrap();
        let grants = NativePathAuthorizations::default();
        let file_text = file.to_string_lossy().to_string();
        let missing = temp.path().join("gone").to_string_lossy().to_string();
        assert_eq!(
            grants.vouch_for_discovered_projects(
                DiscoveryRunKind::AppsAndSessions,
                [file_text.as_str(), missing.as_str()]
            ),
            0
        );
    }

    #[test]
    fn folder_browse_lasts_while_open_but_exact_grants_still_expire() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("Notes");
        let file = temp.path().join("one.md");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let folder_facts = hangar_api::pin_local_user_path(&folder.to_string_lossy())
            .unwrap()
            .facts()
            .clone();
        let file_facts = hangar_api::pin_local_user_path(&file.to_string_lossy())
            .unwrap()
            .facts()
            .clone();
        let Some(long_ago) = Instant::now().checked_sub(PATH_AUTH_TTL + Duration::from_secs(60))
        else {
            return; // the machine has been up for less than the window; nothing to age
        };
        let mut grants = vec![
            PathGrant {
                facts: folder_facts.clone(),
                capability: PathCapability::BrowseTree,
                issued_at: long_ago,
            },
            PathGrant {
                facts: file_facts,
                capability: PathCapability::ViewExact,
                issued_at: long_ago,
            },
        ];
        prune(&mut grants);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].capability, PathCapability::BrowseTree);

        let mut many: Vec<PathGrant> = (0..BROWSE_GRANTS_MAX + 5)
            .map(|_| PathGrant {
                facts: folder_facts.clone(),
                capability: PathCapability::BrowseTree,
                issued_at: Instant::now(),
            })
            .collect();
        prune(&mut many);
        assert_eq!(many.len(), BROWSE_GRANTS_MAX);
    }

    #[test]
    fn browse_grant_is_bound_to_the_native_ancestor_object() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Project");
        let child = root.join("notes.md");
        let sibling = temp.path().join("Project-secret");
        let sibling_child = sibling.join("notes.md");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        std::fs::write(&child, b"inside").unwrap();
        std::fs::write(&sibling_child, b"outside").unwrap();

        let grants = NativePathAuthorizations::default();
        let scope = hangar_api::pin_local_user_path(&root.to_string_lossy()).unwrap();
        grants
            .insert(scope.facts().clone(), PathCapability::BrowseTree)
            .unwrap();
        drop(scope);

        let prompted = Cell::new(false);
        let inside = grants
            .authorize_exact_or_prompt(
                &child.to_string_lossy(),
                PathCapability::ViewExact,
                |_, _| {
                    prompted.set(true);
                    Ok(false)
                },
            )
            .unwrap();
        assert!(!prompted.get());
        inside.verify().unwrap();

        let prompted = Cell::new(false);
        assert!(grants
            .authorize_exact_or_prompt(
                &sibling_child.to_string_lossy(),
                PathCapability::ViewExact,
                |_, _| {
                    prompted.set(true);
                    Ok(false)
                },
            )
            .is_err());
        assert!(prompted.get());
    }

    #[cfg(windows)]
    #[test]
    fn case_distinct_ntfs_sibling_cannot_reuse_a_browse_grant() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("case-parent");
        std::fs::create_dir(&parent).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = parent.join("Foo");
        let lower = parent.join("foo");
        std::fs::create_dir(&upper).unwrap();
        std::fs::create_dir(&lower).unwrap();
        let upper_file = upper.join("note.md");
        let lower_file = lower.join("note.md");
        std::fs::write(&upper_file, b"upper").unwrap();
        std::fs::write(&lower_file, b"lower").unwrap();

        let grants = NativePathAuthorizations::default();
        let scope = hangar_api::pin_local_user_path(&upper.to_string_lossy()).unwrap();
        grants
            .insert(scope.facts().clone(), PathCapability::BrowseTree)
            .unwrap();
        drop(scope);

        let prompted = Cell::new(false);
        assert!(grants
            .authorize_exact_or_prompt(
                &lower_file.to_string_lossy(),
                PathCapability::ViewExact,
                |_, _| {
                    prompted.set(true);
                    Ok(false)
                },
            )
            .is_err());
        assert!(prompted.get());
        assert_eq!(std::fs::read(&upper_file).unwrap(), b"upper");
        assert_eq!(std::fs::read(&lower_file).unwrap(), b"lower");
    }
}
