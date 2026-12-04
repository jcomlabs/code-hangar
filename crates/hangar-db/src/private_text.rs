//! Text kept only for files Code Hangar may show.
//!
//! The built-in private-file rules (`hangar_protect::is_sensitive_path` and
//! `protected_level_for_path`) grow when a credential file turns up that they
//! did not name: on 26 Sep 2026, `.env.local`, `.npmrc` or a copied SSH key
//! beside the docs (CH-P2-08). A scan applies the current rules to every file
//! it reads, but a catalog keeps the text an earlier build indexed until that
//! project is scanned again, and search reads that text. Two guards close the
//! gap:
//!
//! * [`purge_text_of_files_now_private`] runs once per [`PRIVATE_TEXT_RULES`]
//!   when the catalog opens. It removes the indexed text of every indexed file
//!   the current rules call private or protected (the full-text row, the
//!   title/headings/links row and the links drawn from that text) and marks the
//!   file private. The file keeps its place in the list with its name, size and
//!   dates. Only indexed files are visited, through the text index and never the
//!   whole inventory, so the pass stays short on a large catalog.
//! * [`is_private_under_current_rules`] also gates search results as they are
//!   read, so text an older build writes back later is still never shown.
//!
//! The preview (`load_preview_record`), the edit gate (`ai_explain_target`)
//! and the project-context list do not rely on the stored flags either: they
//! classify the path again every time they read a row. A file with no indexed
//! text gets its new flags at its project's next scan.
//!
//! The pass only ever removes text, and only the text of files the current
//! rules call private or protected. When rules stop hiding a name (on 26 Sep
//! 2026, documents about credential files such as `.env-setup.md` or
//! `.npmrc.md`, which the first rules of that day called private), the pass
//! leaves its text alone. If an earlier pass or scan already removed that
//! text, the file stays listed as private until its project's next scan,
//! which reads it again (its stored flags no longer match, and no text is
//! stored for it) and indexes it like any other document.

use hangar_protect::{is_sensitive_path, protected_level_for_path};
use rusqlite::{params, Connection};
use std::collections::HashSet;

use super::{delete_document_membership, set_setting, setting_value, DbResult};

/// Which built-in rules the catalog's stored text already obeys. Change it
/// whenever the rules start hiding text they used to index, so every catalog
/// drops that text the next time it opens, once.
///
/// * `2026-09-26`: credential files and their variants (`.env.local`,
///   `.npmrc`, `id_ed25519`).
/// * `2026-09-26.2`: env files named for what they configure
///   (`production.env`, `docker.env`).
/// * `2026-09-26.3`: copies and backups of credential files under the names
///   Windows, browsers and editors give them (`.env - Copy`, ` - Copy.npmrc`,
///   `pgpass (1).conf`, `id_rsa~`), variants of named env files
///   (`docker.env.bak`, `api.env.local`), and a named env file with a
///   document extension (`docker.env.md`).
/// * `2026-10-15`: private keys outside `.ssh`: key and certificate store files
///   (`server.pem`, `tls.key`, `cert.pfx`, `putty.ppk`) and keys named for their use
///   (`deploy_key`, `signing-key`, `deploy_key.old`) (deletion benchmark).
/// * `2026-11-25`: every folder of sign-in keys like `.ssh` (`.aws`, `.gnupg`,
///   `.kube`, and `.azure` in a user's folder), AI and developer tools' sign-in
///   files (`.codex/auth.json`, `.gemini/oauth_creds.json`, `gh/hosts.yml`,
///   `github-copilot/hosts.json` and `apps.json`, `.docker/config.json`), `.p8`
///   keys (`AuthKey_*.p8`), Terraform state, `.my.cnf`, and files of passwords
///   (`passwords.txt`, not programs or pages about them) (SEC-1, narrowed by
///   BV-5 before any release, so no catalog dropped text it now shows).
/// * `2026-11-25.2`: `wp-config.php`, `.yarnrc.yml`, `auth.json` in any folder,
///   `.m2/settings.xml`, `rclone.conf`, `.s3cfg`, `kubeconfig` and
///   `*.kubeconfig`, and every `.p8` file (batch C).
/// * `2026-11-25.3`: `.boto`, `.dockercfg`, Wrangler's `.wrangler/config/default.toml`
///   and hub's `.config/hub` (batch D, DV-3). The same bump makes `auth.json` in a
///   translations folder readable again (DV-7); nothing is dropped for it, and its
///   text comes back at the project's next scan.
/// * `2026-11-26`: WordPress's local database settings, `wp-config-local.php`
///   and `wp-config.local.php` (DV-7).
const PRIVATE_TEXT_RULES: &str = "2026-11-26";
/// Setting that records [`PRIVATE_TEXT_RULES`] once the pass has run. Earlier
/// builds never write it.
const PRIVATE_TEXT_RULES_SETTING: &str = "private_text_rules";

/// Every indexed file with its full path and its path in the project. The
/// text index is walked through its covering primary-key index and each file
/// is looked up by id (`+` keeps SQLite from choosing a per-project index,
/// which would read a whole project for every file).
const INDEXED_FILES_SQL: &str = "SELECT di.project_id, di.node_id, n.path, ni.id, ni.path
     FROM document_index di
     LEFT JOIN node n ON n.id = di.node_id
     LEFT JOIN nav_item ni
       ON ni.node_id = di.node_id AND +ni.project_id = di.project_id";

/// True when the current built-in rules keep this path's text hidden: a
/// private file, or one in a Protected Zone.
pub(crate) fn is_private_under_current_rules(path: &str) -> bool {
    is_sensitive_path(path) || protected_level_for_path(path).is_some()
}

/// One indexed file (one project membership) the current rules call private.
struct NowPrivate {
    project_id: i64,
    node_id: i64,
    nav_id: Option<i64>,
    is_sensitive: bool,
    protected_level: Option<String>,
}

/// Drop the stored text of every indexed file the current rules call private
/// or protected, once per [`PRIVATE_TEXT_RULES`]. Returns how many files lost
/// their text. Runs in one transaction with the setting that records it, so
/// an interrupted pass simply runs again at the next open.
pub(crate) fn purge_text_of_files_now_private(conn: &Connection) -> DbResult<usize> {
    if setting_value(conn, PRIVATE_TEXT_RULES_SETTING)?.as_deref() == Some(PRIVATE_TEXT_RULES) {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction()?;
    let now_private = {
        let mut stmt = tx.prepare(INDEXED_FILES_SQL)?;
        let mut rows = stmt.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let full_path: Option<String> = row.get(2)?;
            let project_path: Option<String> = row.get(4)?;
            // Both spellings, as the scanner classifies them: a folder opened
            // inside `.ssh` or `.git` leaves no protected part in the project
            // path, and the full path carries it.
            let paths = [full_path.as_deref(), project_path.as_deref()];
            let is_sensitive = paths.into_iter().flatten().any(is_sensitive_path);
            let protected_level = paths
                .into_iter()
                .flatten()
                .find_map(protected_level_for_path);
            if is_sensitive || protected_level.is_some() {
                found.push(NowPrivate {
                    project_id: row.get(0)?,
                    node_id: row.get(1)?,
                    nav_id: row.get(3)?,
                    is_sensitive,
                    protected_level,
                });
            }
        }
        found
    };

    let mut purged = HashSet::new();
    for file in &now_private {
        delete_document_membership(&tx, file.project_id, file.node_id)?;
        purged.insert((file.project_id, file.node_id));
        if let Some(nav_id) = file.nav_id {
            // Exactly what the next rebuild of this project's links would
            // drop, since the file is no longer indexed: its outgoing links
            // and link problems, whose evidence quotes its text. Links from
            // other documents to it stay (its name is still listed).
            tx.execute(
                "DELETE FROM edge WHERE source_nav_id = ?1 AND kind = 'markdown_links_to'",
                params![nav_id],
            )?;
            tx.execute(
                "DELETE FROM relationship_issue
                 WHERE source_nav_id = ?1
                   AND kind IN ('unresolved_markdown_link', 'ambiguous_markdown_link')",
                params![nav_id],
            )?;
            tx.execute(
                "UPDATE nav_item
                 SET is_sensitive = MAX(is_sensitive, ?2),
                     protected_level = COALESCE(protected_level, ?3)
                 WHERE id = ?1",
                params![nav_id, i64::from(file.is_sensitive), file.protected_level],
            )?;
        }
        tx.execute(
            "UPDATE node SET protected_level = COALESCE(protected_level, ?2) WHERE id = ?1",
            params![file.node_id, file.protected_level],
        )?;
    }
    set_setting(&tx, PRIVATE_TEXT_RULES_SETTING, PRIVATE_TEXT_RULES)?;
    tx.commit()?;
    Ok(purged.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbError, DocumentSearchOptions, TransientPreviewTarget};
    use hangar_core::{
        display_name_for_path, PreviewMode, PreviewPolicy, PreviewState, ScannedFile,
    };
    use rusqlite::OptionalExtension;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::tempdir;

    /// The first sentence of every "private file" preview refusal.
    const PRIVATE_REASON: &str = "This file's contents are hidden to protect private data.";

    /// Files as they sit beside the docs: (path in the project, a word found
    /// only in its text, private under the current rules).
    const FILES: &[(&str, &str, bool)] = &[
        ("docs/.env.local", "probeenvlocal", true),
        ("docs/.env.production", "probeenvproduction", true),
        ("prompts/.npmrc", "probenpmrc", true),
        ("docs/.pypirc", "probepypirc", true),
        ("docs/.netrc", "probenetrc", true),
        ("docs/.pgpass", "probepgpass", true),
        ("docs/.envrc", "probeenvrc", true),
        ("docs/id_ed25519", "probesshkey", true),
        ("docs/production.env", "probenamedenv", true),
        ("prompts/app.dev.env", "probedottedenv", true),
        // Copies and backups, under the names Windows, a browser and an
        // editor give them, and named env files' variants.
        ("docs/.env - Copy", "probecopiedenv", true),
        ("docs/.env (1)", "probedownloadedenv", true),
        ("prompts/.npmrc~", "probeeditorbackup", true),
        ("docs/id_rsa - Copy", "probecopiedkey", true),
        ("docs/ - Copy.npmrc", "probeexplorernpmrc", true),
        ("docs/pgpass - Copy.conf", "probeexplorerpgpass", true),
        ("docs/docker.env.bak", "probenamedbackup", true),
        ("docs/api.env.local", "probenamedlocal", true),
        ("docs/docker.env.md", "probenameddoc", true),
        ("docs/.env.example", "probetemplate", false),
        ("docs/example.env", "probenamedtemplate", false),
        ("docs/app.sample.env", "probedottedtemplate", false),
        ("docs/id_ed25519.pub", "probepublickey", false),
        ("docs/guide.md", "probeguide", false),
        // Documents and code about credential files, which the first rules
        // of 26 Sep called private: the pass must leave their text.
        ("docs/.env-setup.md", "probesetupdoc", false),
        ("docs/.env.example.md", "probeexampledoc", false),
        ("docs/.npmrc.md", "probeaboutnpm", false),
        ("docs/id_rsa-setup.md", "probekeysetup", false),
        ("docs/id_rsa.go", "probekeycode", false),
    ];

    /// `.env.production` also carries links, whose evidence quotes its text.
    const LINKING_FILE: &str = "docs/.env.production";

    fn body(path: &str, word: &str) -> String {
        if path == LINKING_FILE {
            format!("SYNTHETIC_NOT_A_SECRET={word}\n[guide](guide.md)\n[old notes](missing.md)\n")
        } else {
            format!("SYNTHETIC_NOT_A_SECRET={word}\n")
        }
    }

    fn all_files() -> Vec<(String, String)> {
        FILES
            .iter()
            .map(|(path, word, _)| (path.to_string(), body(path, word)))
            .collect()
    }

    fn absolute(root: &Path, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(root.to_path_buf(), |path, part| path.join(part))
    }

    /// Writes `files` under `root` and stores them as an earlier build did:
    /// its rules called none of them private, so each one is context and its
    /// text is indexed. Returns the project id.
    fn load_as_earlier_build(db: &Db, root: &Path, files: &[(String, String)]) -> i64 {
        let scanned = files
            .iter()
            .map(|(relative, text)| {
                let path = absolute(root, relative);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text).unwrap();
                ScannedFile {
                    absolute_path: path.to_string_lossy().to_string(),
                    relative_path: relative.clone(),
                    display_path: relative.clone(),
                    display_name: display_name_for_path(relative),
                    item_kind: "file".to_string(),
                    is_markdown: relative.ends_with(".md"),
                    is_context: true,
                    is_sensitive: false,
                    protected_level: None,
                    child_count: 0,
                    fully_scanned: true,
                    collapse_default: false,
                    scan_error: None,
                    identity: Some(hangar_fs::inspect_path_identity(&path)),
                    body: Some(text.clone()),
                    body_unchanged: false,
                }
            })
            .collect::<Vec<_>>();
        let root_path = root.to_string_lossy().to_string();
        db.roots_add(&root_path).unwrap();
        db.load_scanned_root(&root_path, &scanned, None).unwrap();
        db.project_id_for_root_path(&root_path).unwrap().unwrap()
    }

    /// What the catalog holds for one file of a project.
    #[derive(Debug)]
    struct Stored {
        node_id: i64,
        is_sensitive: bool,
        protected_level: Option<String>,
        node_protected_level: Option<String>,
        size: Option<i64>,
        text_rows: i64,
        index_rows: i64,
        links_out: i64,
        link_problems: i64,
    }

    fn stored(db: &Db, project_id: i64, path: &str) -> Stored {
        db.with_conn(|conn| {
            let (nav_id, node_id, is_sensitive, protected_level) = conn.query_row(
                "SELECT id, node_id, is_sensitive, protected_level
                 FROM nav_item WHERE project_id = ?1 AND path = ?2",
                params![project_id, path],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)? == 1,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )?;
            let (node_protected_level, size) = conn.query_row(
                "SELECT protected_level, size_apparent FROM node WHERE id = ?1",
                params![node_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let membership = params![node_id, project_id];
            let text_rows = conn.query_row(
                "SELECT COUNT(*) FROM document_fts WHERE node_id = ?1 AND project_id = ?2",
                membership,
                |row| row.get(0),
            )?;
            let index_rows = conn.query_row(
                "SELECT COUNT(*) FROM document_index WHERE node_id = ?1 AND project_id = ?2",
                membership,
                |row| row.get(0),
            )?;
            let links_out = conn.query_row(
                "SELECT COUNT(*) FROM edge WHERE source_nav_id = ?1",
                params![nav_id],
                |row| row.get(0),
            )?;
            let link_problems = conn.query_row(
                "SELECT COUNT(*) FROM relationship_issue WHERE source_nav_id = ?1",
                params![nav_id],
                |row| row.get(0),
            )?;
            Ok(Stored {
                node_id,
                is_sensitive,
                protected_level,
                node_protected_level,
                size,
                text_rows,
                index_rows,
                links_out,
                link_problems,
            })
        })
        .unwrap()
    }

    fn text_anywhere(db: &Db, word: &str) -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM document_fts
                 WHERE body LIKE '%' || ?1 || '%' OR headings LIKE '%' || ?1 || '%'",
                params![word],
                |row| row.get(0),
            )?)
        })
        .unwrap()
    }

    fn forget_the_pass(db: &Db) {
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM setting WHERE key = ?1",
                params![PRIVATE_TEXT_RULES_SETTING],
            )?;
            Ok(())
        })
        .unwrap();
    }

    /// CH-P2-08, the upgrade: a catalog an earlier build filled still held the
    /// text of `.env.local`, `.npmrc` or a copied key beside the docs, and
    /// search showed it. The first open by this build drops that text (and the
    /// links drawn from it) without a scan; each file stays listed, private,
    /// with its size. Templates and public keys keep their text.
    #[test]
    fn opening_a_catalog_from_an_earlier_build_drops_text_that_is_now_private() {
        let dir = tempdir().unwrap();
        let catalog = dir.path().join("catalog.sqlite3");
        let root = dir.path().join("project");
        let project_id = {
            let db = Db::open(&catalog).unwrap();
            let project_id = load_as_earlier_build(&db, &root, &all_files());
            // What the earlier build left behind: every text stored (search
            // already leaves the private ones out as it reads them), and the
            // link and link problem drawn from `.env.production`.
            for (path, word, _) in FILES {
                assert_eq!(text_anywhere(&db, word), 1, "{path}");
                assert_eq!(stored(&db, project_id, path).text_rows, 1, "{path}");
            }
            let linking = stored(&db, project_id, LINKING_FILE);
            assert_eq!((linking.links_out, linking.link_problems), (1, 1));
            // Earlier builds never recorded this pass.
            forget_the_pass(&db);
            project_id
        };

        let db = Db::open(&catalog).unwrap();
        for (path, word, private) in FILES {
            let hits = db.search_documents(word, 10).unwrap();
            let file = stored(&db, project_id, path);
            let preview = db
                .file_preview_with_policy(
                    file.node_id,
                    PreviewMode::Source,
                    false,
                    PreviewPolicy::default(),
                )
                .unwrap();
            if *private {
                assert!(hits.is_empty(), "{path}: its text is still searchable");
                assert_eq!(
                    text_anywhere(&db, word),
                    0,
                    "{path}: its text is still stored"
                );
                assert_eq!((file.text_rows, file.index_rows), (0, 0), "{path}");
                assert!(file.is_sensitive, "{path} must be marked private");
                assert_eq!(
                    file.protected_level.as_deref(),
                    Some("no_preview"),
                    "{path}"
                );
                assert_eq!(
                    file.node_protected_level.as_deref(),
                    Some("no_preview"),
                    "{path}"
                );
                assert_eq!((file.links_out, file.link_problems), (0, 0), "{path}");
                // Still listed, with its size: names, sizes and dates only.
                assert!(file.size.is_some_and(|size| size > 0), "{path}");
                assert_eq!(preview.state, PreviewState::Blocked, "{path}");
                assert!(preview.source.is_none(), "{path}");
                assert!(
                    preview
                        .blocked_reason
                        .as_deref()
                        .is_some_and(|reason| reason.starts_with(PRIVATE_REASON)),
                    "{path}: {:?}",
                    preview.blocked_reason
                );
            } else {
                assert_eq!(hits.len(), 1, "{path} must stay searchable");
                assert_eq!((file.text_rows, file.index_rows), (1, 1), "{path}");
                assert!(
                    !file.is_sensitive && file.protected_level.is_none(),
                    "{path}"
                );
                assert_eq!(preview.state, PreviewState::Ready, "{path}");
                assert!(preview.source.unwrap().contains(word), "{path}");
            }
        }
        db.with_conn(|conn| {
            assert_eq!(
                setting_value(conn, PRIVATE_TEXT_RULES_SETTING)?.as_deref(),
                Some(PRIVATE_TEXT_RULES)
            );
            // The next open has nothing to do.
            assert_eq!(purge_text_of_files_now_private(conn)?, 0);
            Ok(())
        })
        .unwrap();
    }

    /// A catalog that already had the pass for earlier rules of 26 Sep has
    /// the text of files those rules didn't name indexed: `production.env`
    /// (before `.2`), a copy Explorer made of `.npmrc` or a named env file's
    /// backup (before `.3`). The current rules run the pass once more, then no
    /// more, and it leaves the text of a template and of a document the
    /// current rules no longer hide (`.env-setup.md`, private before `.3`).
    #[test]
    fn a_catalog_that_had_the_earlier_rules_runs_the_pass_again_once() {
        const NOW_PRIVATE: &[(&str, &str)] = &[
            ("docs/production.env", "probenamedenv"),
            ("docs/ - Copy.npmrc", "probeexplorernpmrc"),
            ("docs/docker.env.bak", "probenamedbackup"),
        ];
        const STILL_SHOWN: &[(&str, &str)] = &[
            ("docs/example.env", "probenamedtemplate"),
            ("docs/.env-setup.md", "probesetupdoc"),
        ];
        for earlier_rules in ["2026-09-26", "2026-09-26.2"] {
            let db = Db::open_memory().unwrap();
            let dir = tempdir().unwrap();
            let files = NOW_PRIVATE
                .iter()
                .chain(STILL_SHOWN)
                .map(|(path, word)| (path.to_string(), body(path, word)))
                .collect::<Vec<_>>();
            let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
            db.with_conn(|conn| {
                set_setting(conn, PRIVATE_TEXT_RULES_SETTING, earlier_rules)?;
                assert_eq!(
                    purge_text_of_files_now_private(conn)?,
                    NOW_PRIVATE.len(),
                    "after {earlier_rules}"
                );
                assert_eq!(
                    setting_value(conn, PRIVATE_TEXT_RULES_SETTING)?.as_deref(),
                    Some(PRIVATE_TEXT_RULES)
                );
                assert_eq!(purge_text_of_files_now_private(conn)?, 0);
                Ok(())
            })
            .unwrap();
            for (path, word) in NOW_PRIVATE {
                assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
                assert_eq!(text_anywhere(&db, word), 0, "{path}");
                assert!(stored(&db, project_id, path).is_sensitive, "{path}");
            }
            for (path, word) in STILL_SHOWN {
                assert_eq!(db.search_documents(word, 10).unwrap().len(), 1, "{path}");
                let file = stored(&db, project_id, path);
                assert_eq!((file.text_rows, file.index_rows), (1, 1), "{path}");
                assert!(
                    !file.is_sensitive && file.protected_level.is_none(),
                    "{path}"
                );
            }
        }
    }

    /// SEC-1: a catalog that had the pass for the rules of 15 Oct indexed the
    /// text of credential stores those rules didn't name. The current rules
    /// drop it once, and leave documents and programs about passwords alone.
    #[test]
    fn a_catalog_from_the_october_rules_drops_the_credential_stores_once() {
        const NOW_PRIVATE: &[(&str, &str)] = &[
            ("docs/.kube/config.md", "probekubeconfig"),
            ("docs/.docker/config.json", "probedockerauth"),
            ("docs/.aws/notes.md", "probeawsnotes"),
            ("docs/.codex/auth.json", "probecodexauth"),
            ("docs/.gemini/oauth_creds.json", "probegeminicreds"),
            ("docs/gh/hosts.yml", "probeghhosts"),
            ("docs/github-copilot/apps.json", "probecopilotapps"),
            ("docs/AuthKey_ABC123.p8", "probeauthkey"),
            ("docs/terraform.tfstate", "probetfstate"),
            ("docs/terraform.tfstate.backup", "probetfbackup"),
            ("docs/.my.cnf", "probemycnf"),
            ("docs/passwords.txt", "probepasswords"),
            ("docs/auth.json", "probeplainauth"),
        ];
        const STILL_SHOWN: &[(&str, &str)] = &[
            ("docs/password-reset.md", "probepasswordreset"),
            ("docs/passwords.py", "probepasswordcode"),
            ("docs/hosts.yml", "probeplainhosts"),
            ("docs/docker/notes.md", "probedockernotes"),
        ];
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let files = NOW_PRIVATE
            .iter()
            .chain(STILL_SHOWN)
            .map(|(path, word)| (path.to_string(), body(path, word)))
            .collect::<Vec<_>>();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
        db.with_conn(|conn| {
            set_setting(conn, PRIVATE_TEXT_RULES_SETTING, "2026-10-15")?;
            assert_eq!(purge_text_of_files_now_private(conn)?, NOW_PRIVATE.len());
            assert_eq!(purge_text_of_files_now_private(conn)?, 0);
            Ok(())
        })
        .unwrap();
        for (path, word) in NOW_PRIVATE {
            assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
            assert_eq!(text_anywhere(&db, word), 0, "{path}");
            let file = stored(&db, project_id, path);
            assert!(
                file.is_sensitive || file.protected_level.is_some(),
                "{path}"
            );
        }
        for (path, word) in STILL_SHOWN {
            assert_eq!(db.search_documents(word, 10).unwrap().len(), 1, "{path}");
        }
    }

    /// Batch C: a catalog that had the pass for the rules of 25 Nov indexed
    /// sign-in files those rules didn't name (`wp-config.php`, `.yarnrc.yml`,
    /// `auth.json`, `.m2/settings.xml`, `rclone.conf`, `.s3cfg`, `kubeconfig`)
    /// and `.p8` files not named for a key. The current rules drop their text
    /// once, and leave templates and documents about them alone.
    #[test]
    fn a_catalog_from_the_25_november_rules_drops_the_new_sign_in_files_once() {
        const NOW_PRIVATE: &[(&str, &str)] = &[
            ("docs/wp-config.php", "probewpconfig"),
            ("docs/.yarnrc.yml", "probeyarnrc"),
            ("docs/composer/auth.json", "probecomposerauth"),
            ("docs/.m2/settings.xml", "probemavensettings"),
            ("docs/rclone.conf", "proberclone"),
            ("docs/.s3cfg", "probes3cfg"),
            ("docs/deploy/kubeconfig", "probekubeconfigfile"),
            ("docs/prod.kubeconfig", "probenamedkubeconfig"),
            ("docs/apns.p8", "probeapnskey"),
        ];
        const STILL_SHOWN: &[(&str, &str)] = &[
            ("docs/wp-config-sample.php", "probewpsample"),
            ("docs/.yarnrc.yml.example", "probeyarnexample"),
            ("docs/kubeconfig.md", "probekubedoc"),
            ("docs/settings.xml", "probeplainsettings"),
        ];
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let files = NOW_PRIVATE
            .iter()
            .chain(STILL_SHOWN)
            .map(|(path, word)| (path.to_string(), body(path, word)))
            .collect::<Vec<_>>();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
        db.with_conn(|conn| {
            set_setting(conn, PRIVATE_TEXT_RULES_SETTING, "2026-11-25")?;
            assert_eq!(purge_text_of_files_now_private(conn)?, NOW_PRIVATE.len());
            assert_eq!(purge_text_of_files_now_private(conn)?, 0);
            Ok(())
        })
        .unwrap();
        for (path, word) in NOW_PRIVATE {
            assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
            assert_eq!(text_anywhere(&db, word), 0, "{path}");
            let file = stored(&db, project_id, path);
            assert!(
                file.is_sensitive || file.protected_level.is_some(),
                "{path}"
            );
        }
        for (path, word) in STILL_SHOWN {
            assert_eq!(db.search_documents(word, 10).unwrap().len(), 1, "{path}");
        }
    }

    /// Batch D (DV-3, DV-7): a catalog that had the pass for batch C's rules indexed
    /// `.boto`, `.dockercfg`, Wrangler's and hub's sign-in files. The current rules drop
    /// their text once; look-alikes and an `auth.json` in a translations folder keep it.
    #[test]
    fn a_catalog_from_the_batch_c_rules_drops_the_batch_d_sign_in_files_once() {
        const NOW_PRIVATE: &[(&str, &str)] = &[
            ("docs/.boto", "probeboto"),
            ("docs/.dockercfg", "probedockercfg"),
            ("docs/.wrangler/config/default.toml", "probewrangler"),
            ("docs/.config/hub", "probehubtoken"),
            ("docs/config/auth.json", "probeconfigauth"),
        ];
        const STILL_SHOWN: &[(&str, &str)] = &[
            ("docs/.boto.example", "probetemplateofgsutil"),
            ("docs/config/default.toml", "probeplaindefault"),
            ("docs/hub", "probeplainhub"),
            ("docs/locales/en/auth.json", "probelocaleauth"),
        ];
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let files = NOW_PRIVATE
            .iter()
            .chain(STILL_SHOWN)
            .map(|(path, word)| (path.to_string(), body(path, word)))
            .collect::<Vec<_>>();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
        db.with_conn(|conn| {
            set_setting(conn, PRIVATE_TEXT_RULES_SETTING, "2026-11-25.2")?;
            // `config/auth.json` was already private under batch C's rules, but this
            // earlier-build catalog indexed it: it goes too.
            assert_eq!(purge_text_of_files_now_private(conn)?, NOW_PRIVATE.len());
            assert_eq!(purge_text_of_files_now_private(conn)?, 0);
            Ok(())
        })
        .unwrap();
        for (path, word) in NOW_PRIVATE {
            assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
            assert_eq!(text_anywhere(&db, word), 0, "{path}");
            let file = stored(&db, project_id, path);
            assert!(
                file.is_sensitive || file.protected_level.is_some(),
                "{path}"
            );
        }
        for (path, word) in STILL_SHOWN {
            assert_eq!(db.search_documents(word, 10).unwrap().len(), 1, "{path}");
        }
    }

    /// DV-7: a catalog that had the pass for batch D's rules indexed WordPress's local
    /// database settings. The current rules drop their text once; the template and a
    /// look-alike keep it.
    #[test]
    fn a_catalog_from_the_batch_d_rules_drops_the_local_wordpress_settings_once() {
        const NOW_PRIVATE: &[(&str, &str)] = &[
            ("docs/wp-config-local.php", "probewplocaldash"),
            ("docs/wp-config.local.php", "probewplocaldot"),
        ];
        const STILL_SHOWN: &[(&str, &str)] = &[
            ("docs/wp-config-sample.php", "probewpsampleagain"),
            ("docs/wp-config-locale.php", "probewplocalelookalike"),
        ];
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let files = NOW_PRIVATE
            .iter()
            .chain(STILL_SHOWN)
            .map(|(path, word)| (path.to_string(), body(path, word)))
            .collect::<Vec<_>>();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
        db.with_conn(|conn| {
            set_setting(conn, PRIVATE_TEXT_RULES_SETTING, "2026-11-25.3")?;
            assert_eq!(purge_text_of_files_now_private(conn)?, NOW_PRIVATE.len());
            assert_eq!(purge_text_of_files_now_private(conn)?, 0);
            Ok(())
        })
        .unwrap();
        for (path, word) in NOW_PRIVATE {
            assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
            assert_eq!(text_anywhere(&db, word), 0, "{path}");
            let file = stored(&db, project_id, path);
            assert!(
                file.is_sensitive || file.protected_level.is_some(),
                "{path}"
            );
        }
        for (path, word) in STILL_SHOWN {
            assert_eq!(db.search_documents(word, 10).unwrap().len(), 1, "{path}");
        }
    }

    /// The other direction: rules that stop hiding a name. On 26 Sep the
    /// first rules called documents about credential files private
    /// (`.env-setup.md`, `.npmrc.md`, `id_rsa-setup.md`), so a scan never
    /// indexed them and an earlier pass removed their text. The current pass
    /// never restores or removes anything for them; the project's next scan
    /// reads them again and indexes them, the resident scan that compares
    /// against the last one as well as a full one.
    #[test]
    fn a_file_the_rules_stop_hiding_gets_its_text_back_at_the_next_scan() {
        const DOCUMENTS: &[(&str, &str)] = &[
            ("docs/.env-setup.md", "probesetupdoc"),
            ("docs/.env.example.md", "probeexampledoc"),
            ("docs/.env.example.txt", "probeexampletext"),
            ("docs/.npmrc.md", "probeaboutnpm"),
            ("docs/id_rsa-setup.md", "probekeysetup"),
            ("docs/id_rsa.go", "probekeycode"),
        ];
        const PRIVATE: (&str, &str) = ("docs/.env.local", "probeenvlocal");
        for resident in [true, false] {
            let dir = tempdir().unwrap();
            let db = Db::open(dir.path().join("catalog.sqlite3")).unwrap();
            let root = dir.path().join("project");
            let files = DOCUMENTS
                .iter()
                .chain([&PRIVATE])
                .map(|(path, word)| (path.to_string(), body(path, word)))
                .collect::<Vec<_>>();
            let project_id = load_as_earlier_build(&db, &root, &files);
            // What an earlier pass under the first rules left for each
            // document: no text, flagged private and not to be previewed.
            db.with_conn(|conn| {
                for (path, _) in DOCUMENTS {
                    let (nav_id, node_id): (i64, i64) = conn.query_row(
                        "SELECT id, node_id FROM nav_item WHERE project_id = ?1 AND path = ?2",
                        params![project_id, path],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?;
                    delete_document_membership(conn, project_id, node_id)?;
                    conn.execute(
                        "UPDATE nav_item SET is_sensitive = 1, protected_level = 'no_preview'
                         WHERE id = ?1",
                        params![nav_id],
                    )?;
                    conn.execute(
                        "UPDATE node SET protected_level = 'no_preview' WHERE id = ?1",
                        params![node_id],
                    )?;
                }
                set_setting(conn, PRIVATE_TEXT_RULES_SETTING, "2026-09-26.2")?;
                // The current pass drops only what is private now.
                assert_eq!(purge_text_of_files_now_private(conn)?, 1);
                Ok(())
            })
            .unwrap();
            for (path, word) in DOCUMENTS {
                assert!(db.search_documents(word, 10).unwrap().is_empty(), "{path}");
                let file = stored(&db, project_id, path);
                assert_eq!((file.text_rows, file.index_rows), (0, 0), "{path}");
                // Until the next scan, the stored flags keep it private.
                assert!(file.is_sensitive, "{path}");
            }

            let root_path = root.to_string_lossy().to_string();
            let mut writer = db.open_write_session().unwrap();
            assert_eq!(writer.begin_root_scan(&root_path).unwrap(), project_id);
            // As the app scans: the resident scan compares against the last
            // one and hashes what it reads; a scan the user starts does not.
            let fingerprints = resident.then(|| writer.active_root_body_fingerprints(project_id));
            let limits = if resident {
                hangar_fs::ScanLimits::root_scan()
            } else {
                hangar_fs::ScanLimits {
                    worker_count: 4,
                    ..hangar_fs::ScanLimits::root_scan()
                }
            };
            hangar_fs::scan_inventory_stream(
                &root,
                None,
                limits,
                fingerprints.as_ref(),
                || false,
                |_, _, _| {},
                |batch| {
                    writer
                        .persist_batch(project_id, &batch)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .unwrap();
            writer
                .finish_root_scan(project_id, &root_path, None)
                .unwrap();

            let scan = if resident {
                "resident scan"
            } else {
                "full scan"
            };
            for (path, word) in DOCUMENTS {
                assert_eq!(
                    db.search_documents(word, 10).unwrap().len(),
                    1,
                    "{scan}: {path} must be searchable again"
                );
                let file = stored(&db, project_id, path);
                assert_eq!((file.text_rows, file.index_rows), (1, 1), "{scan}: {path}");
                assert!(!file.is_sensitive, "{scan}: {path}");
                assert!(file.protected_level.is_none(), "{scan}: {path}");
                assert!(file.node_protected_level.is_none(), "{scan}: {path}");
                let preview = db
                    .file_preview_with_policy(
                        file.node_id,
                        PreviewMode::Source,
                        false,
                        PreviewPolicy::default(),
                    )
                    .unwrap();
                assert_eq!(preview.state, PreviewState::Ready, "{scan}: {path}");
                assert!(preview.source.unwrap().contains(word), "{scan}: {path}");
            }
            let (path, word) = PRIVATE;
            assert!(db.search_documents(word, 10).unwrap().is_empty(), "{scan}");
            assert!(stored(&db, project_id, path).is_sensitive, "{scan}");
        }
    }

    /// The pass runs once per rules version, so a catalog that already had it
    /// opens without walking the text index. Text an older build writes back
    /// after that (its stored flags say "not private") is still left out of
    /// search, and a page of results still fills with text that may be shown.
    #[test]
    fn search_leaves_out_private_text_written_after_the_pass() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        // The private files use the word three times, so they rank first.
        let mut files = (0..5)
            .map(|index| {
                (
                    format!("docs/.env.stage{index}"),
                    "fillprobe fillprobe fillprobe\n".to_string(),
                )
            })
            .collect::<Vec<_>>();
        files.extend(
            (0..3).map(|index| (format!("docs/notes{index}.md"), "fillprobe\n".to_string())),
        );
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &files);
        db.with_conn(|conn| {
            assert_eq!(
                purge_text_of_files_now_private(conn)?,
                0,
                "this catalog already had the pass for these rules"
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(stored(&db, project_id, "docs/.env.stage0").text_rows, 1);

        for (limit, shown, truncated) in [(2, 2, true), (3, 3, false), (10, 3, false)] {
            let result = db
                .search_documents_filtered(DocumentSearchOptions {
                    query: "fillprobe",
                    project_id: None,
                    indexed_kind: None,
                    path_filter: None,
                    name_filter: None,
                    include_fixture_projects: true,
                    limit,
                })
                .unwrap();
            assert_eq!(result.hits.len(), shown, "limit {limit}: {:?}", result.hits);
            assert_eq!(result.truncated, truncated, "limit {limit}");
            assert!(
                result
                    .hits
                    .iter()
                    .all(|hit| hit.path.starts_with("docs/notes")),
                "limit {limit}: {:?}",
                result.hits
            );
        }
    }

    /// The preview refuses these files by their name alone, whatever an
    /// earlier build stored for them, with the wording every private file
    /// gets; so does the first frame of a file opened from Explorer.
    #[test]
    fn the_preview_refuses_credential_files_whatever_was_stored() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let root = dir.path().join("project");
        let project_id = load_as_earlier_build(&db, &root, &all_files());
        for (path, word, private) in FILES {
            let file = stored(&db, project_id, path);
            let preview = db
                .file_preview_with_policy(
                    file.node_id,
                    PreviewMode::Rendered,
                    false,
                    PreviewPolicy::default(),
                )
                .unwrap();
            let on_disk = absolute(&root, path);
            let identity = hangar_fs::inspect_path_identity(&on_disk);
            let absolute_path = on_disk.to_string_lossy().to_string();
            let first_frame = Db::transient_file_preview_first_frame(
                TransientPreviewTarget {
                    node_id: -1,
                    project_id,
                    absolute_path: &absolute_path,
                    relative_path: path,
                    policy_path: &absolute_path,
                    identity: &identity,
                    outside_projects: false,
                },
                PreviewMode::Source,
                PreviewPolicy::default(),
            );
            for (label, shown) in [("preview", &preview), ("first frame", &first_frame)] {
                if *private {
                    assert_eq!(shown.state, PreviewState::Blocked, "{label} of {path}");
                    assert!(shown.source.is_none(), "{label} of {path}");
                    assert!(shown.rendered_html.is_none(), "{label} of {path}");
                    assert!(
                        shown
                            .blocked_reason
                            .as_deref()
                            .is_some_and(|reason| reason.starts_with(PRIVATE_REASON)),
                        "{label} of {path}: {:?}",
                        shown.blocked_reason
                    );
                } else {
                    assert_eq!(shown.state, PreviewState::Ready, "{label} of {path}");
                    let text = shown
                        .source
                        .clone()
                        .or_else(|| shown.rendered_html.clone())
                        .unwrap_or_default();
                    assert!(text.contains(word), "{label} of {path}: {text}");
                }
            }
        }
    }

    /// Project context lists these files by name like any doc, but marks them
    /// private whatever an earlier build stored, so nothing that trusts the
    /// flags passes them on as ordinary context.
    #[test]
    fn project_context_marks_credential_files_private_whatever_was_stored() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &all_files());
        let context = db.project_context_files(project_id).unwrap();
        for (path, _, private) in FILES {
            let file = context
                .iter()
                .find(|file| file.path == *path)
                .unwrap_or_else(|| panic!("{path} must stay listed"));
            assert_eq!(file.is_sensitive, *private, "{path}");
            assert_eq!(file.protected_level.is_some(), *private, "{path}");
        }
    }

    /// The in-app editor, its version compare and the project checks resolve a
    /// file through `ai_explain_target` and refuse private ones. Like the
    /// preview, it classifies the full path by the current rules, whatever an
    /// earlier build stored.
    #[cfg(feature = "mutation")]
    #[test]
    fn the_edit_gate_refuses_credential_files_whatever_was_stored() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let project_id = load_as_earlier_build(&db, &dir.path().join("project"), &all_files());
        for (path, _, private) in FILES {
            let file = stored(&db, project_id, path);
            let target = db.ai_explain_target(file.node_id).unwrap().unwrap();
            assert_eq!(target.is_sensitive, *private, "{path}");
            assert_eq!(target.protected_level.is_some(), *private, "{path}");
        }
    }

    /// A folder opened inside `.git` (or `.ssh`) leaves no protected part in
    /// the project path: the pass classifies the full path too, as the
    /// scanner does, and drops text an early build indexed there.
    #[test]
    fn the_pass_classifies_the_full_path_too() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let git = dir.path().join("repo").join(".git");
        let project_id = load_as_earlier_build(
            &db,
            &git,
            &[("README.md".to_string(), "# probegitnotes\n".to_string())],
        );
        assert_eq!(db.search_documents("probegitnotes", 10).unwrap().len(), 1);
        forget_the_pass(&db);
        db.with_conn(|conn| {
            assert_eq!(purge_text_of_files_now_private(conn)?, 1);
            Ok(())
        })
        .unwrap();
        assert!(db.search_documents("probegitnotes", 10).unwrap().is_empty());
        let readme = stored(&db, project_id, "README.md");
        assert_eq!((readme.text_rows, readme.index_rows), (0, 0));
        assert_eq!(readme.protected_level.as_deref(), Some("no_preview"));
        // Protected, not private: the flags say what the scanner would.
        assert!(!readme.is_sensitive);
    }

    /// A scan by this build replaces the text an earlier build indexed with
    /// the name only: the scanner never reads the private files, and the
    /// template and public key keep their text.
    #[test]
    fn a_rescan_drops_text_an_earlier_build_indexed() {
        let dir = tempdir().unwrap();
        let db = Db::open(dir.path().join("catalog.sqlite3")).unwrap();
        let root = dir.path().join("project");
        let project_id = load_as_earlier_build(&db, &root, &all_files());
        let root_path = root.to_string_lossy().to_string();
        let outcome = hangar_fs::scan_markdown_context_root(&root).unwrap();
        let mut writer = db.open_write_session().unwrap();
        assert_eq!(writer.begin_root_scan(&root_path).unwrap(), project_id);
        writer.persist_batch(project_id, &outcome.files).unwrap();
        writer
            .finish_root_scan(project_id, &root_path, None)
            .unwrap();

        for (path, word, private) in FILES {
            let file = stored(&db, project_id, path);
            let hits = db.search_documents(word, 10).unwrap();
            if *private {
                assert!(hits.is_empty(), "{path}: its text is still searchable");
                assert_eq!((file.text_rows, file.index_rows), (0, 0), "{path}");
                assert!(file.is_sensitive, "{path}");
                assert_eq!(
                    file.protected_level.as_deref(),
                    Some("no_preview"),
                    "{path}"
                );
            } else {
                assert_eq!(hits.len(), 1, "{path} must stay searchable");
                assert_eq!((file.text_rows, file.index_rows), (1, 1), "{path}");
            }
        }
        let scanned = |path: &str| {
            outcome
                .files
                .iter()
                .find(|file| file.relative_path == path)
                .unwrap()
        };
        assert!(scanned("docs/.env.local").body.is_none());
        assert!(scanned("docs/.env.example").body.is_some());
    }

    /// The pass walks the text index and looks each file up by id. A plan that
    /// scanned the inventory (`node`, `nav_item`) would read every file of a
    /// large catalog at start-up.
    #[test]
    fn the_pass_walks_the_text_index_not_the_inventory() {
        let db = Db::open_memory().unwrap();
        let details = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {INDEXED_FILES_SQL}"))?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(3))?;
                rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
            })
            .unwrap();
        assert!(
            details.iter().any(|step| step.starts_with("SCAN di")),
            "{details:?}"
        );
        assert!(
            details
                .iter()
                .filter(|step| !step.starts_with("SCAN di"))
                .all(|step| step.starts_with("SEARCH")),
            "only lookups by id after the index walk: {details:?}"
        );
        assert!(
            details.iter().any(|step| step.contains("idx_nav_node")),
            "{details:?}"
        );
    }

    /// A new catalog records the rules at its first open, so no later open
    /// walks the text index for them again.
    #[test]
    fn a_fresh_catalog_records_the_rules_at_its_first_open() {
        let db = Db::open_memory().unwrap();
        let recorded = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT value FROM setting WHERE key = ?1",
                        params![PRIVATE_TEXT_RULES_SETTING],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?)
            })
            .unwrap();
        assert_eq!(recorded.as_deref(), Some(PRIVATE_TEXT_RULES));
    }
}
