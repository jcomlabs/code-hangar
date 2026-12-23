//! A temporary look (an ad-hoc root, which is what older Viewers created) must
//! never show up as one of your projects: not in Overview, search, Quick Open,
//! duplicates, "shared by N projects", Start over's count, Recent, pinned,
//! comments, the edit/AI gate or connected-app grants.

use super::*;
use hangar_core::FileIdentity;
use tempfile::tempdir;

fn identity(size: u64) -> FileIdentity {
    FileIdentity {
        size_apparent: Some(size),
        size_allocated: Some(size),
        modified_at: None,
        readonly: false,
        is_symlink: false,
        is_reparse: false,
        reparse_kind: None,
        volume_id: None,
        inode_key: None,
        link_count: None,
        inaccessible: false,
        error: None,
    }
}

fn scanned(root: &Path, relative: &str, body: &str) -> ScannedFile {
    let absolute = relative
        .split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part));
    if let Some(parent) = absolute.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&absolute, body).unwrap();
    let name = relative.rsplit('/').next().unwrap().to_string();
    ScannedFile {
        absolute_path: absolute.to_string_lossy().into_owned(),
        relative_path: relative.to_string(),
        display_path: relative.to_string(),
        display_name: name,
        item_kind: "file".to_string(),
        is_markdown: relative.ends_with(".md"),
        is_context: true,
        is_sensitive: false,
        protected_level: None,
        child_count: 0,
        fully_scanned: true,
        collapse_default: false,
        scan_error: None,
        identity: Some(identity(body.len() as u64)),
        body: Some(body.to_string()),
        body_unchanged: false,
    }
}

/// Register (or open as a temporary look) `root` and load `files` into it.
fn load(db: &Db, root: &Path, adhoc: bool, files: &[ScannedFile]) -> (String, i64) {
    let path = root.to_string_lossy().into_owned();
    if adhoc {
        db.roots_add_adhoc(&path).unwrap();
    } else {
        db.roots_add(&path).unwrap();
    }
    db.load_scanned_root(&path, files, None).unwrap();
    let project_id = db.project_id_for_root_path(&path).unwrap().unwrap();
    (path, project_id)
}

fn node_for(db: &Db, project_id: i64, relative: &str) -> i64 {
    db.nav_node_for_relative_path(project_id, relative)
        .unwrap()
        .expect("scanned file")
}

#[test]
fn a_temporary_look_is_left_out_of_every_global_view() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let project_root = workspace.path().join("project");
    let look_root = workspace.path().join("look");
    let body = "zephyrword appears here\n";
    let (_, project_id) = load(
        &db,
        &project_root,
        false,
        &[scanned(&project_root, "README.md", body)],
    );
    let before = db.dashboard_summary_filtered(false).unwrap();
    let (_, look_id) = load(
        &db,
        &look_root,
        true,
        &[
            scanned(&look_root, "notes.md", body),
            scanned(&look_root, "zephyr-notes.md", "other text\n"),
        ],
    );

    // Overview counts.
    let after = db.dashboard_summary_filtered(false).unwrap();
    assert_eq!(after, before);

    // Quick Open and search, filtered before their limits.
    assert!(db
        .quick_open("zephyr", 50)
        .unwrap()
        .iter()
        .all(|hit| hit.project_id != look_id));
    let search = |project: Option<i64>| {
        db.search_documents_filtered(DocumentSearchOptions {
            query: "zephyrword",
            project_id: project,
            indexed_kind: None,
            path_filter: None,
            name_filter: None,
            include_fixture_projects: true,
            limit: 20,
        })
        .unwrap()
        .hits
    };
    let everywhere = search(None);
    assert!(everywhere.iter().any(|hit| hit.project_id == project_id));
    assert!(everywhere.iter().all(|hit| hit.project_id != look_id));
    // Asking for the look by id still works (a temporary look's own search).
    assert!(search(Some(look_id))
        .iter()
        .any(|hit| hit.project_id == look_id));

    // Duplicates: the look's copy only shows when the look is asked for.
    let duplicates = db
        .duplicate_candidates_filtered(Some(0), None, None, None, false, 100)
        .unwrap();
    assert!(duplicates
        .groups
        .iter()
        .flat_map(|group| group.members.iter())
        .all(|member| member.project_id != look_id));

    // Recent and pinned.
    let look_node = node_for(&db, look_id, "notes.md");
    let project_node = node_for(&db, project_id, "README.md");
    db.with_writer(|conn| {
        insert_recent(conn, look_node, look_id, "file")?;
        insert_recent(conn, project_node, project_id, "file")?;
        // Rows an older version wrote for a look.
        conn.execute(
            "INSERT INTO recent_item(node_id, project_id, item_kind, opened_at) VALUES(?1, ?2, 'file', '2099-01-01')",
            params![look_node, look_id],
        )?;
        conn.execute(
            "INSERT INTO pinned_item(node_id, project_id, item_kind, pinned_at) VALUES(?1, ?2, 'file', '2099-01-01')",
            params![look_node, look_id],
        )?;
        Ok(())
    })
    .unwrap();
    let recent = db.recent_items_list(50).unwrap();
    assert!(recent
        .iter()
        .any(|item| item.project_id == Some(project_id)));
    assert!(recent.iter().all(|item| item.project_id != Some(look_id)));
    assert!(db
        .pinned_items_list()
        .unwrap()
        .iter()
        .all(|item| item.project_id != Some(look_id)));

    // Start over counts only real projects.
    assert_eq!(db.start_over(StartOverMode::EraseRecovery, &[]).unwrap(), 1);
}

#[test]
fn a_look_over_a_parent_folder_does_not_make_project_files_look_shared() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let project_root = workspace.path().join("app");
    let (project_path, project_id) = load(
        &db,
        &project_root,
        false,
        &[scanned(&project_root, "README.md", "shared?\n")],
    );
    let project_node = node_for(&db, project_id, "README.md");
    // Scan the parent as a temporary look: the same file gets a second membership.
    let parent = workspace.path();
    let (look_path, look_id) = load(
        &db,
        parent,
        true,
        &[scanned(parent, "app/README.md", "shared?\n")],
    );
    assert_eq!(node_for(&db, look_id, "app/README.md"), project_node);
    let ids = db
        .with_read_conn(|conn| load_node_project_ids(conn, project_node))
        .unwrap();
    assert_eq!(ids, vec![project_id]);

    // Closing the look: no workflow invalidation for the registered project
    // and its scan cache stays.
    db.with_writer(|conn| {
        conn.execute(
            "INSERT INTO relationship_index_state(project_id, family, schema_version, state)
             VALUES(?1, ?2, ?3, 'ready')
             ON CONFLICT(project_id, family) DO UPDATE SET state = 'ready'",
            params![
                project_id,
                RELATIONSHIP_FAMILY_WORKFLOW,
                RELATIONSHIP_SCHEMA_VERSION
            ],
        )?;
        for path in [
            format!("{project_path}\\README.md"),
            format!("{look_path}\\loose.md"),
        ] {
            conn.execute(
                "INSERT OR REPLACE INTO scan_cache(path, mtime, size) VALUES(?1, '1', 1)",
                params![path],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let look_root_id = db
        .with_read_conn(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM scan_root WHERE path = ?1",
                params![look_path],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(db.discard_leftover_adhoc_roots().unwrap(), 1);
    assert!(!db.root_is_adhoc(look_root_id).unwrap());
    let (state, cached): (String, Vec<String>) = db
        .with_read_conn(|conn| {
            let state = conn.query_row(
                "SELECT state FROM relationship_index_state WHERE project_id = ?1 AND family = ?2",
                params![project_id, RELATIONSHIP_FAMILY_WORKFLOW],
                |row| row.get(0),
            )?;
            let mut stmt = conn.prepare("SELECT path FROM scan_cache ORDER BY path")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            Ok((state, collect_rows(rows)?))
        })
        .unwrap();
    assert_eq!(state, "ready");
    assert_eq!(cached, vec![format!("{project_path}\\README.md")]);
    // The registered project and its file are untouched.
    assert_eq!(node_for(&db, project_id, "README.md"), project_node);
}

#[test]
fn recent_is_kept_per_project_and_a_look_never_moves_or_trims_it() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let inner = workspace.path().join("inner");
    let (_, inner_id) = load(&db, &inner, false, &[scanned(&inner, "a.md", "a\n")]);
    let (_, outer_id) = load(
        &db,
        workspace.path(),
        false,
        &[scanned(workspace.path(), "inner/a.md", "a\n")],
    );
    let node = node_for(&db, inner_id, "a.md");
    db.with_writer(|conn| {
        insert_recent(conn, node, inner_id, "file")?;
        insert_recent(conn, node, outer_id, "file")
    })
    .unwrap();
    let recent = db.recent_items_list(10).unwrap();
    let projects: HashSet<Option<i64>> = recent
        .iter()
        .filter(|item| item.node_id == node)
        .map(|item| item.project_id)
        .collect();
    assert_eq!(projects, HashSet::from([Some(inner_id), Some(outer_id)]));

    // A full Recent list is not trimmed by opening something in a look.
    let look = tempdir().unwrap();
    let (_, look_id) = load(
        &db,
        look.path(),
        true,
        &[scanned(look.path(), "x.md", "x\n")],
    );
    let look_node = node_for(&db, look_id, "x.md");
    db.with_writer(|conn| {
        for index in 0..RECENT_LIMIT {
            conn.execute(
                "INSERT INTO recent_item(node_id, project_id, item_kind, opened_at) VALUES(?1, ?2, 'file', ?3)",
                params![node, inner_id, format!("2000-01-01T00:00:{index:02}")],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let count = |db: &Db| {
        db.with_read_conn(|conn| {
            Ok(
                conn.query_row("SELECT COUNT(*) FROM recent_item", [], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap()
    };
    let before = count(&db);
    db.with_writer(|conn| insert_recent(conn, look_node, look_id, "file"))
        .unwrap();
    assert_eq!(count(&db), before);
}

#[test]
fn comments_are_refused_in_a_temporary_look_and_kept_for_projects() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let look_root = workspace.path().join("look");
    let (_, look_id) = load(&db, &look_root, true, &[scanned(&look_root, "a.md", "a\n")]);
    let look_node = node_for(&db, look_id, "a.md");
    for node in [look_node, look_id] {
        let error = db.comment_add(node, "a note", "user", "user").unwrap_err();
        assert_eq!(error.to_string(), COMMENT_IN_TEMPORARY_LOOK);
    }
    assert!(db.comments_for_node(look_node).unwrap().is_empty());

    // Once the folder is one of your projects, comments work.
    db.roots_add(&look_root.to_string_lossy()).unwrap();
    let comment = db.comment_add(look_node, "a note", "user", "user").unwrap();
    assert_eq!(comment.project_id, Some(look_id));
}

#[cfg(feature = "mutation")]
#[test]
fn the_edit_and_ai_gate_accepts_only_files_in_a_registered_project() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let look_root = workspace.path().join("look");
    let (look_path, look_id) = load(&db, &look_root, true, &[scanned(&look_root, "a.md", "a\n")]);
    let node = node_for(&db, look_id, "a.md");
    assert!(db.ai_explain_target(node).unwrap().is_none());
    assert!(db.ai_explain_project_paths(node).unwrap().is_empty());
    db.roots_add(&look_path).unwrap();
    assert!(db.ai_explain_target(node).unwrap().is_some());
    assert_eq!(db.ai_explain_project_paths(node).unwrap(), vec![look_path]);
}

#[test]
fn removing_a_project_takes_it_out_of_connected_app_grants() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let root = workspace.path().join("granted");
    let (path, project_id) = load(&db, &root, false, &[scanned(&root, "a.md", "a\n")]);
    grant(&db, &[project_id, 424242]);
    let root_id = db
        .roots_list()
        .unwrap()
        .into_iter()
        .find(|candidate| same_root_path(&candidate.path, &path))
        .unwrap()
        .id;
    db.roots_remove_from_list(root_id, RemovedProjectNotes::Delete)
        .unwrap();
    let grants: String = db
        .with_read_conn(|conn| {
            Ok(
                conn.query_row("SELECT project_ids_json FROM automation_agent", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(grants, "[424242]");
}

#[cfg(feature = "agent_automation")]
fn grant(db: &Db, project_ids: &[i64]) {
    db.automation_register("app", "hash", &[], project_ids)
        .unwrap();
}

/// The grant table as a Connector edition leaves it: this edition must prune
/// it too, because it can remove a project a Connector grant still names.
#[cfg(not(feature = "agent_automation"))]
fn grant(db: &Db, project_ids: &[i64]) {
    db.with_writer(|conn| {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS automation_agent (
               id INTEGER PRIMARY KEY, name TEXT NOT NULL, token_hash TEXT NOT NULL,
               scopes_json TEXT NOT NULL, project_ids_json TEXT NOT NULL,
               enabled INTEGER NOT NULL, created_at TEXT NOT NULL, last_seen_at TEXT)",
        )?;
        conn.execute(
            "INSERT INTO automation_agent(name, token_hash, scopes_json, project_ids_json, enabled, created_at)
             VALUES('app', 'hash', '[]', ?1, 1, 'now')",
            params![serde_json::to_string(project_ids).unwrap()],
        )?;
        Ok(())
    })
    .unwrap();
}

fn same_root_path(left: &str, right: &str) -> bool {
    display_path_for_path(left).eq_ignore_ascii_case(&display_path_for_path(right))
}

#[cfg(feature = "agent_automation")]
#[test]
fn a_connected_app_never_reaches_a_temporary_look_through_a_stale_id() {
    let db = Db::open_memory().unwrap();
    let workspace = tempdir().unwrap();
    let project_root = workspace.path().join("project");
    let look_root = workspace.path().join("look");
    let (_, project_id) = load(
        &db,
        &project_root,
        false,
        &[scanned(&project_root, "a.md", "a\n")],
    );
    let (_, look_id) = load(&db, &look_root, true, &[scanned(&look_root, "b.md", "b\n")]);
    let agent = db
        .automation_register(
            "app",
            "token-hash",
            &["read_structure".to_string()],
            &[project_id, look_id, 999_999],
        )
        .unwrap();
    let authenticated = db.automation_authenticate("token-hash").unwrap().unwrap();
    assert_eq!(authenticated.project_ids, vec![project_id]);
    let by_id = db.automation_agent_by_id(agent.id).unwrap().unwrap();
    assert_eq!(by_id.project_ids, vec![project_id]);
}
