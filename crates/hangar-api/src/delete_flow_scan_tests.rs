//! Review & clean › Delete on a project the real scanner recorded (live QA of
//! 2026-09-25). The plan, the mutation scope the Free up space panel reads
//! and the Delete check are built from a real scan of real folders and real
//! junctions, through the same calls the app makes; nothing is hand-written
//! into the inventory. The JSON the webview receives is pinned too, so the
//! desktop tests (review-impact-view.test.ts, delete-link-hold.test.tsx)
//! feed the exact same shape.

use super::*;
#[cfg(feature = "agent_automation")]
use crate::delete_flow::mutation_delete_check_including_after_native_yes_for_test;
use crate::{roots_add, scan_start, scan_status};

thread_local! {
    static OWNED_TEST_SCRATCH: std::cell::RefCell<Vec<hangar_test_fixtures::scratch::ScratchDir>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn unique_temp_dir(name: &str) -> PathBuf {
    let scratch =
        hangar_test_fixtures::scratch::ScratchDir::in_root(&std::env::temp_dir(), name).unwrap();
    let path = scratch.path().to_path_buf();
    OWNED_TEST_SCRATCH.with(|owned| owned.borrow_mut().push(scratch));
    path
}

/// A scratch folder outside AppData (the temp folder is inside it, and a
/// temporary look never changes anything in AppData).
fn unique_dir_outside_appdata(name: &str) -> PathBuf {
    // The repository itself can sit inside AppData (the QA run copies it under %TEMP%),
    // so take the first base the system-folder rule itself accepts.
    let system = crate::system_folder_keys();
    let candidates: Vec<PathBuf> = [
        Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("target"),
        ),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
        std::env::var_os("SystemDrive")
            .map(|drive| PathBuf::from(format!("{}\\", drive.to_string_lossy()))),
    ]
    .into_iter()
    .flatten()
    .map(|base| base.join("ch-look-scratch"))
    .collect();
    let base = candidates
        .iter()
        .find_map(|base| {
            std::fs::create_dir_all(base).ok()?;
            let full = base.canonicalize().ok()?;
            let full = PathBuf::from(
                full.to_string_lossy()
                    .strip_prefix(r"\\?\")
                    .map(str::to_string)
                    .unwrap_or_else(|| full.to_string_lossy().into_owned()),
            );
            (!crate::touches_system_folder(&full.join("probe").to_string_lossy(), &system))
                .then_some(full)
        })
        .expect("a scratch folder outside Windows' own folders");
    let scratch = hangar_test_fixtures::scratch::ScratchDir::in_root(&base, name).unwrap();
    let path = scratch.path().to_path_buf();
    OWNED_TEST_SCRATCH.with(|owned| owned.borrow_mut().push(scratch));
    path
}

/// Opens a folder as a temporary look, waits for it to be read, and returns
/// its project id.
fn open_temporary_look(state: &AppState, folder: &Path) -> i64 {
    let look = crate::investigate_folder(
        state,
        folder.to_string_lossy().to_string(),
        Some("balanced".to_string()),
    )
    .unwrap();
    let started = Instant::now();
    loop {
        let status = scan_status(state, look.job_id.clone()).unwrap();
        if matches!(
            status.state.as_str(),
            "completed" | "cancelled" | "partial" | "failed"
        ) {
            assert_eq!(status.state, "completed", "{status:?}");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "scan timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    while state.inventory_mutation_gate.try_write().is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "scan never finished"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);
    let report = crate::investigation_report(state, look.root_id).unwrap();
    report.root_node_id.expect("the folder's node")
}

// Keep ownership until AppState and its worker handles have dropped at test end.
fn finish_owned_test_dir(root: impl AsRef<Path>) -> std::io::Result<()> {
    let root = root.as_ref();
    OWNED_TEST_SCRATCH.with(|owned| {
        let owned = owned.borrow();
        owned
            .iter()
            .any(|scratch| scratch.path() == root)
            .then_some(())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "test scratch was not owned")
            })
    })
}

/// A real junction at `link` pointing to `target`.
fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

/// The app's own file-backed data (the scan writer needs a real file).
fn app_state(root: &Path) -> AppState {
    let state = AppState::open(root.join("data").join("code-hangar.db")).unwrap();
    let started = Instant::now();
    loop {
        let status = state.startup_status();
        assert_ne!(status.state, "failed", "{}", status.message);
        if status.state == "ready" {
            return state;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "startup timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Register `project` and scan it exactly as the app does; the project id.
fn scan_for_real(state: &AppState, project: &Path) -> i64 {
    let root = roots_add(state, project.to_string_lossy().to_string()).unwrap();
    let job = scan_start(state, Some(vec![root.id]), Some("balanced".to_string())).unwrap();
    let started = Instant::now();
    loop {
        let status = scan_status(state, job.clone()).unwrap();
        if matches!(
            status.state.as_str(),
            "completed" | "cancelled" | "partial" | "failed"
        ) {
            assert_eq!(status.state, "completed", "{status:?}");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "scan timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // The scan's finishing work holds the inventory lock; wait for it.
    let started = Instant::now();
    loop {
        if let Ok(guard) = state.inventory_mutation_gate.try_write() {
            drop(guard);
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "scan never finished"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // And the scan thread itself has ended, so none outlives the test.
    assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);
    state
        .db()
        .unwrap()
        .project_id_for_root_path(&root.path)
        .unwrap()
        .expect("the scanned project")
}

/// The node the tree shows for `relative` (the project itself for "").
fn node_for(state: &AppState, project_id: i64, relative: &str) -> i64 {
    if relative.is_empty() {
        return project_id;
    }
    fn find(items: &[hangar_core::NavItem], relative: &str) -> Option<i64> {
        items.iter().find_map(|item| {
            if item.path.replace('/', "\\") == relative {
                item.node_id
            } else {
                find(&item.children, relative)
            }
        })
    }
    let tree = crate::project_nav_tree(state, project_id).unwrap();
    find(&tree, relative).unwrap_or_else(|| panic!("{relative} is not in the tree"))
}

/// Review & clean's cleanup check for one node.
fn plan_for(state: &AppState, node_id: i64) -> OperationPlan {
    crate::operation_plan_build(state, node_id, "Review & clean".to_string(), None).unwrap()
}

fn scope_json(plan: &OperationPlan) -> serde_json::Value {
    serde_json::to_value(plan).unwrap()["mutationScope"].clone()
}

fn write_files(project: &Path, files: &[&str]) {
    for file in files {
        let path = project.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("// {file}")).unwrap();
    }
}

/// The live repro (C:\CH-accept\linkhold), rebuilt in a temp folder:
/// package.json, src\index.js, two packages in node_modules and a junction
/// node_modules\self back to the project.
fn live_repro(name: &str) -> (PathBuf, PathBuf) {
    let root = unique_temp_dir(name);
    let project = root.join("linkhold");
    write_files(&project, &["package.json", "src\\index.js"]);
    for file in ["f1", "f2", "f3", "f4", "f5", "f6"] {
        write_files(&project, &[&format!("node_modules\\left-pad\\{file}.js")]);
    }
    for file in ["g1", "g2", "g3", "g4"] {
        write_files(&project, &[&format!("node_modules\\kind-of\\{file}.js")]);
    }
    junction(&project.join("node_modules").join("self"), &project);
    (root, project)
}

/// The live repro, reviewed at node_modules: the scan keeps node_modules as
/// one item and never lists its files or the junction inside it, so there is
/// nothing the delete could check one by one. The plan now says so (not
/// "private or shared", which the screen said with 0 of each), and the
/// Delete check agrees: no files, no link hold.
#[test]
fn node_modules_is_one_unlisted_item_and_the_plan_says_so() {
    let (root, project) = live_repro("ch-scanned-node-modules");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);

    let plan = plan_for(&state, node_for(&state, project_id, "node_modules"));
    // Exactly what the Free up space panel receives.
    assert_eq!(
        scope_json(&plan),
        serde_json::json!({
            "fileCount": 0, "fileBytes": 0,
            "protectedFileCount": 0, "protectedFileBytes": 0,
            "retainedCount": 1, "retainedPaths": ["node_modules"],
            "unlistedFolderCount": 1, "unlistedFolderPaths": ["node_modules"],
            "linkCount": 0
        })
    );
    assert!(plan.shared_assets.is_empty() && plan.sensitive_files.is_empty());
    let check = mutation_delete_check(&state, plan, "backupThenDelete".to_string(), None).unwrap();
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 0);
    assert!(
        check.link_hold.is_none(),
        "the junction inside isn't listed"
    );

    std::fs::remove_dir(project.join("node_modules").join("self")).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// The live repro, reviewed as the whole project: package.json and
/// src\index.js can go; node_modules stays as one item, so the project
/// folder can't end up empty and the check must not say it would.
#[test]
fn the_whole_project_keeps_node_modules_and_never_claims_an_empty_folder() {
    let (root, project) = live_repro("ch-scanned-whole-project");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);

    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let scope = scope_json(&plan);
    assert_eq!(scope["fileCount"], 2);
    assert_eq!(
        scope["unlistedFolderPaths"],
        serde_json::json!(["node_modules"])
    );
    assert_eq!(scope["linkCount"], 0);
    for mode in ["backupThenDelete", "noBackup"] {
        let check = mutation_delete_check(&state, plan.clone(), mode.to_string(), None).unwrap();
        assert!(check.blocker.is_none(), "{mode}: {:?}", check.blocker);
        assert_eq!(check.ready.files, 2, "{mode}");
        assert!(!check.folder_would_empty, "{mode}: node_modules stays");
        assert!(check.link_hold.is_none(), "{mode}");
    }
    assert!(project.join("package.json").exists());

    std::fs::remove_dir(project.join("node_modules").join("self")).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// A project whose junction sits in a folder the scan lists (lib\self back to
/// the project): the plan has files to delete, so Delete… opens, and the
/// Delete check reaches the dialog with the link hold, for the project
/// (the link points to it: 0 levels above) and for lib (1 level above).
fn listed_link_project(name: &str) -> (PathBuf, PathBuf) {
    let root = unique_temp_dir(name);
    let project = root.join("linked");
    write_files(&project, &["package.json", "src\\index.js", "lib\\util.js"]);
    junction(&project.join("lib").join("self"), &project);
    (root, project)
}

#[test]
fn a_scanned_junction_in_a_listed_folder_reaches_the_delete_dialog_as_a_link_hold() {
    let (root, project) = listed_link_project("ch-scanned-listed-link");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);

    for (relative, files, levels_above) in [("", 3, 0), ("lib", 1, 1)] {
        let plan = plan_for(&state, node_for(&state, project_id, relative));
        let scope = scope_json(&plan);
        // Delete… is enabled from these counts: files, and one link that stays.
        assert_eq!(scope["fileCount"], files, "{relative:?}");
        assert_eq!(scope["linkCount"], 1, "{relative:?}");
        assert_eq!(scope["unlistedFolderCount"], 0, "{relative:?}");
        let check =
            mutation_delete_check(&state, plan, "backupThenDelete".to_string(), None).unwrap();
        assert!(check.blocker.is_none(), "{relative:?}: {:?}", check.blocker);
        assert_eq!(
            check.ready.files, 0,
            "{relative:?}: the hold keeps every file"
        );
        // Exactly what the Delete dialog receives.
        let mut wire = serde_json::to_value(&check).unwrap();
        #[cfg(feature = "agent_automation")]
        assert!(wire["linkHold"]["approvalCapability"]["challenge"]
            .as_str()
            .is_some_and(|value| value.len() == 64));
        #[cfg(not(feature = "agent_automation"))]
        assert!(wire["linkHold"].get("approvalCapability").is_none());
        wire["linkHold"]
            .as_object_mut()
            .unwrap()
            .remove("approvalCapability");
        assert_eq!(
            wire["linkHold"],
            serde_json::json!({
                "links": [{
                    "path": "lib\\self",
                    "target": project.to_string_lossy(),
                    "levelsAbove": levels_above
                }],
                "linksTotal": 1,
                "unread": 0,
                "passable": true,
                "passed": false
            }),
            "{relative:?}"
        );
    }

    std::fs::remove_dir(project.join("lib").join("self")).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// AI Connector: a model Yes remains advisory. The distinct one-shot local
/// approval passes the hold of the scanned list; the delete takes every file
/// and the link stays.
#[cfg(feature = "agent_automation")]
#[test]
fn a_local_approval_passes_the_hold_of_a_scanned_list_independently_of_model_advice() {
    let (root, project) = listed_link_project("ch-scanned-link-pass");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));

    let none = crate::UnlistedInclude::default();
    let (hold, node_id, fingerprint, _) =
        crate::link_hold::plan_link_hold(&state, &plan, none).unwrap();
    let subject = hold.subject.clone().expect("a hold that may be passed");
    let key = crate::link_hold::pass_key(node_id, &fingerprint, "noBackup", &subject, none);
    state.link_hold_answers.record_yes(&key, &subject);
    let advisory_only =
        mutation_delete_check_with(&state, plan.clone(), "noBackup".to_string(), None, true)
            .unwrap();
    assert_eq!(advisory_only.blocker.unwrap().code, "linkHoldNoApproval");

    let offered = mutation_delete_check_including(
        &state,
        plan.clone(),
        "noBackup".to_string(),
        None,
        false,
        none,
    )
    .unwrap();
    let capability = offered
        .link_hold
        .and_then(|hold| hold.approval_capability)
        .expect("the completed held check offers one local capability");
    let passed = mutation_delete_check_including_after_native_yes_for_test(
        &state,
        plan,
        "noBackup".to_string(),
        None,
        true,
        capability,
        none,
    )
    .unwrap();
    assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
    assert_eq!(passed.ready.files, 3);
    assert!(passed.link_hold.as_ref().is_some_and(|hold| hold.passed));
    let grant = mutation_delete_confirm(
        &state,
        passed.preview_id.clone().unwrap(),
        passed.digest.clone().unwrap(),
        "noBackup".to_string(),
        passed.ready.files,
        true,
    )
    .unwrap()
    .grant;
    let summary = mutation_delete_start(
        &state,
        grant,
        passed.preview_id.unwrap(),
        passed.digest.unwrap(),
        "noBackup".to_string(),
    )
    .unwrap();
    assert_eq!(summary.done_files, 3, "{summary:?}");
    let link = project.join("lib").join("self");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
    assert!(!project.join("package.json").exists());

    std::fs::remove_dir(&link).unwrap();
    finish_owned_test_dir(root).unwrap();
}

// ---- Folders the scan keeps as one item  ----

// "Tudo deve poder ser apagável, desde que devidamente assinalado e avisado":
// ticked in the Delete dialog, node_modules (and the like) is listed now,
// every file inside is checked one by one, a link inside is found and holds
// the list like any other link, and .git needs its own tick.

const PACKAGES: UnlistedInclude = UnlistedInclude {
    rebuildable: true,
    git: false,
    caches: false,
    private: false,
    protected: false,
};
const PACKAGES_AND_HISTORY: UnlistedInclude = UnlistedInclude {
    rebuildable: true,
    git: true,
    caches: false,
    private: false,
    protected: false,
};
/// Package folders and the shared caches other programs use, the Git history left out.
const PACKAGES_AND_CACHES: UnlistedInclude = UnlistedInclude {
    rebuildable: true,
    git: false,
    caches: true,
    private: false,
    protected: false,
};

fn check_including(
    state: &AppState,
    plan: &OperationPlan,
    mode: &str,
    backup_id: Option<i64>,
    past_link_hold: bool,
    include: UnlistedInclude,
) -> DeleteCheck {
    mutation_delete_check_including(
        state,
        plan.clone(),
        mode.to_string(),
        backup_id,
        past_link_hold,
        include,
    )
    .unwrap()
}

#[cfg(feature = "agent_automation")]
fn check_including_with_local_approval(
    state: &AppState,
    plan: &OperationPlan,
    mode: &str,
    backup_id: Option<i64>,
    include: UnlistedInclude,
) -> DeleteCheck {
    let offered = mutation_delete_check_including(
        state,
        plan.clone(),
        mode.to_string(),
        backup_id,
        false,
        include,
    )
    .unwrap();
    let capability = offered
        .link_hold
        .and_then(|hold| hold.approval_capability)
        .expect("the completed held check offers one local capability");
    mutation_delete_check_including_after_native_yes_for_test(
        state,
        plan.clone(),
        mode.to_string(),
        backup_id,
        true,
        capability,
        include,
    )
    .unwrap()
}

fn enter(state: &AppState) -> String {
    crate::mutation_token_issue(state, "enter_mutation_mode".to_string())
        .unwrap()
        .token
}

/// Confirm and run a checked delete; the summary.
fn confirm_and_start(state: &AppState, check: DeleteCheck, acknowledged: bool) -> DeleteSummary {
    let grant = mutation_delete_confirm(
        state,
        check.preview_id.clone().unwrap(),
        check.digest.clone().unwrap(),
        check.mode.clone(),
        check.ready.files,
        acknowledged,
    )
    .unwrap()
    .grant;
    mutation_delete_start(
        state,
        grant,
        check.preview_id.unwrap(),
        check.digest.unwrap(),
        check.mode,
    )
    .unwrap()
}

/// The live repro reviewed at node_modules with node_modules ticked: its ten
/// files join the list, and the junction node_modules\self back to the
/// project (one level above the folder being cleaned) is found and holds the
/// whole list, in the counts-only check and in the full one alike. Not ticked,
/// nothing changes: the folder stays as one item and is reported as such.
#[test]
fn a_ticked_node_modules_is_listed_and_the_link_inside_it_holds_the_list() {
    let (root, project) = live_repro("ch-scanned-unlisted-hold");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, "node_modules"));

    let untouched = check_including(
        &state,
        &plan,
        "noBackup",
        None,
        false,
        UnlistedInclude::default(),
    );
    assert!(untouched.blocker.is_none(), "{:?}", untouched.blocker);
    assert_eq!(untouched.ready.files, 0);
    assert!(untouched.link_hold.is_none());
    let wire = serde_json::to_value(&untouched).unwrap();
    assert_eq!(wire["unlisted"][0]["path"], "node_modules");
    assert_eq!(wire["unlisted"][0]["kind"], "rebuildable");
    assert_eq!(wire["unlisted"][0]["included"], false);
    assert_eq!(wire["unlisted"][0]["files"], 0);

    for mode in ["backupThenDelete", "noBackup"] {
        let check = check_including(&state, &plan, mode, None, false, PACKAGES);
        assert!(check.blocker.is_none(), "{mode}: {:?}", check.blocker);
        assert_eq!(check.ready.files, 0, "{mode}: the hold keeps every file");
        let mut wire = serde_json::to_value(&check).unwrap();
        #[cfg(feature = "agent_automation")]
        assert!(wire["linkHold"]["approvalCapability"]["generation"]
            .as_u64()
            .is_some());
        #[cfg(not(feature = "agent_automation"))]
        assert!(wire["linkHold"].get("approvalCapability").is_none());
        wire["linkHold"]
            .as_object_mut()
            .unwrap()
            .remove("approvalCapability");
        assert_eq!(
            wire["linkHold"],
            serde_json::json!({
                "links": [{
                    "path": "node_modules\\self",
                    "target": project.to_string_lossy(),
                    "levelsAbove": 1
                }],
                "linksTotal": 1,
                "unread": 0,
                "passable": true,
                "passed": false
            }),
            "{mode}"
        );
        let folder = &check.unlisted[0];
        assert!(folder.included && !folder.unreadable, "{mode}: {folder:?}");
        assert_eq!((folder.files, folder.links), (10, 1), "{mode}");
    }
    // The Local edition never passes the hold, ticked or not.
    #[cfg(not(feature = "agent_automation"))]
    {
        let refused = check_including(&state, &plan, "noBackup", None, true, PACKAGES);
        assert_eq!(refused.blocker.unwrap().code, "linkHold");
    }
    assert!(project
        .join("node_modules")
        .join("left-pad")
        .join("f1.js")
        .exists());

    std::fs::remove_dir(project.join("node_modules").join("self")).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// AI Connector: model answers do not pass the hold, whether they describe the
/// ticked or unticked list. Only the local approval for the list WITH
/// node_modules ticked passes it. Then the delete takes the ten files inside
/// node_modules, one by one; the junction stays,
/// is never followed, and the project's own files outside the folder being
/// cleaned are untouched.
#[cfg(feature = "agent_automation")]
#[test]
fn a_local_approval_for_the_ticked_list_passes_the_hold_inside_node_modules() {
    let (root, project) = live_repro("ch-scanned-unlisted-pass");
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, "node_modules"));

    let (hold, node_id, fingerprint, unlisted) =
        crate::link_hold::plan_link_hold(&state, &plan, PACKAGES).unwrap();
    assert_eq!(unlisted[0].links, 1);
    let subject = hold.subject.clone().expect("a hold that may be passed");
    // A model Yes about the list without node_modules ticked counts for nothing here.
    let unticked = crate::link_hold::pass_key(
        node_id,
        &fingerprint,
        "noBackup",
        &subject,
        UnlistedInclude::default(),
    );
    state.link_hold_answers.record_yes(&unticked, &subject);
    let refused = check_including(&state, &plan, "noBackup", None, true, PACKAGES);
    assert_eq!(refused.blocker.unwrap().code, "linkHoldNoApproval");

    let key = crate::link_hold::pass_key(node_id, &fingerprint, "noBackup", &subject, PACKAGES);
    state.link_hold_answers.record_yes(&key, &subject);
    let still_advisory = check_including(&state, &plan, "noBackup", None, true, PACKAGES);
    assert_eq!(still_advisory.blocker.unwrap().code, "linkHoldNoApproval");
    let passed = check_including_with_local_approval(&state, &plan, "noBackup", None, PACKAGES);
    assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
    assert_eq!(passed.ready.files, 10);
    assert!(passed.link_hold.as_ref().is_some_and(|hold| hold.passed));
    let summary = confirm_and_start(&state, passed, true);
    assert_eq!(summary.done_files, 10, "{summary:?}");
    let link = project.join("node_modules").join("self");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
    assert!(!project
        .join("node_modules")
        .join("kind-of")
        .join("g1.js")
        .exists());
    assert!(project.join("package.json").exists());
    assert!(project.join("src").join("index.js").exists());

    std::fs::remove_dir(&link).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// Live 26 Sep (linkhold2): the Second opinion about a link hold no longer
/// says the live check is incomplete just because of the link Code Hangar
/// deliberately never follows. Built from a real scan, through the same
/// preview the app shows before the person approves a send (nothing is sent).
#[cfg(feature = "online_ai")]
#[test]
fn the_link_hold_question_of_a_scanned_list_states_the_kept_link_as_a_fact() {
    let root = unique_temp_dir("ch-scanned-linkhold2");
    let project = root.join("linkhold2");
    write_files(
        &project,
        &[
            "lib\\readme.txt",
            "lib\\util\\u1.js",
            "lib\\util\\u2.js",
            "lib\\util\\u3.js",
        ],
    );
    junction(&project.join("lib").join("self"), &project);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, "lib"));
    let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
    let (id, _) = state
        .plan_jobs
        .create_running(plan.target.node_id, "Review & clean".into());
    state.plan_jobs.complete(&id, plan, report);
    crate::decision_provider_set(
        &state,
        hangar_core::SecondOpinionConfig {
            source: "jev".into(),
            jev: Some(hangar_core::JevEntryConfig {
                runs_at: "typesafe".into(),
                address: String::new(),
                model: String::new(),
            }),
        },
    )
    .unwrap();
    let body = crate::decision_provider_preview_in(
        &state,
        &crate::DecisionContext::ReviewDeleteLinks {
            plan_job_id: id,
            mode: "noBackup".into(),
            unlisted: UnlistedInclude::default(),
        },
        None,
    )
    .unwrap()
    .request_body;
    assert!(
        body.contains(
            "The link is kept and never followed; the size and last-changed date of every other recorded entry were checked now."
        ),
        "{body}"
    );
    assert!(
        !body.contains("Live target verification is incomplete"),
        "{body}"
    );
    assert!(!body.contains("live identities"), "{body}");
    assert!(
        !body.contains("linkhold2") && !body.contains("readme"),
        "{body}"
    );

    std::fs::remove_dir(project.join("lib").join("self")).unwrap();
    finish_owned_test_dir(root).unwrap();
}

/// CH-P2-23: the plain Second opinion about Delete (no link hold) is asked about
/// the list the person will delete, so the folders the scan keeps as one item
/// that are ticked go into its findings, in counts only, and a different set of
/// ticks is a different request. Through the preview the app shows before a
/// send (nothing is sent).
#[cfg(feature = "online_ai")]
#[test]
fn the_plain_delete_question_carries_the_ticked_unlisted_folders() {
    let root = unique_temp_dir("ch-scanned-unlisted-ask");
    let project = root.join("repo");
    write_files(&project, &["package.json", "src\\index.js"]);
    let git = project.join(".git");
    std::fs::create_dir_all(git.join("objects").join("ab")).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(git.join("config"), "[core]\n").unwrap();
    std::fs::write(git.join("objects").join("ab").join("cdef"), "blob").unwrap();
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
    let (id, _) = state
        .plan_jobs
        .create_running(plan.target.node_id, "Review & clean".into());
    state.plan_jobs.complete(&id, plan, report);
    crate::decision_provider_set(
        &state,
        hangar_core::SecondOpinionConfig {
            source: "jev".into(),
            jev: Some(hangar_core::JevEntryConfig {
                runs_at: "typesafe".into(),
                address: String::new(),
                model: String::new(),
            }),
        },
    )
    .unwrap();
    let ask = |unlisted: UnlistedInclude| {
        crate::decision_provider_preview_in(
            &state,
            &crate::DecisionContext::ReviewDelete {
                plan_job_id: id.clone(),
                mode: "noBackup".into(),
                unlisted,
            },
            None,
        )
        .unwrap()
        .request_body
    };
    let plain = ask(UnlistedInclude::default());
    let packages = ask(PACKAGES);
    let history = ask(PACKAGES_AND_HISTORY);
    assert!(!plain.contains("scan keeps as one item"), "{plain}");
    // Ticking only the package folders leaves .git out, and the question says it stays.
    assert!(
        packages.contains("1 folder the scan keeps as one item stays as it is"),
        "{packages}"
    );
    assert!(
        history.contains("The person chose to include 1 Git history folder (3 files"),
        "{history}"
    );
    assert!(history.contains("which no tool rebuilds"), "{history}");
    assert_ne!(plain, packages);
    assert_ne!(packages, history);

    finish_owned_test_dir(root).unwrap();
}

/// A project with a Git folder: .git is listed only with its own tick
/// (ticking the package and build folders never includes the history), and
/// then its files can be deleted like any other.
#[test]
fn git_history_needs_its_own_tick() {
    let root = unique_temp_dir("ch-scanned-git");
    let project = root.join("repo");
    write_files(&project, &["package.json", "src\\index.js"]);
    let git = project.join(".git");
    std::fs::create_dir_all(git.join("objects").join("ab")).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(git.join("config"), "[core]\n").unwrap();
    std::fs::write(git.join("objects").join("ab").join("cdef"), "blob").unwrap();
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    assert_eq!(
        scope_json(&plan)["unlistedFolderPaths"],
        serde_json::json!([".git"])
    );

    for include in [UnlistedInclude::default(), PACKAGES] {
        let check = check_including(&state, &plan, "noBackup", None, false, include);
        assert!(check.blocker.is_none(), "{include:?}: {:?}", check.blocker);
        assert_eq!(check.ready.files, 2, "{include:?}");
        assert!(!check.folder_would_empty, "{include:?}: .git stays");
        assert_eq!(check.unlisted[0].kind, "git");
        assert!(!check.unlisted[0].included, "{include:?}");
    }
    let history = check_including(&state, &plan, "noBackup", None, false, PACKAGES_AND_HISTORY);
    assert!(history.blocker.is_none(), "{:?}", history.blocker);
    assert_eq!(history.ready.files, 5);
    assert!(history.unlisted[0].included);
    assert_eq!(history.unlisted[0].files, 3);
    let summary = confirm_and_start(&state, history, true);
    assert_eq!(summary.done_files, 5, "{summary:?}");
    assert!(!git.join("HEAD").exists());

    finish_owned_test_dir(root).unwrap();
}

/// Private files inside a ticked folder still stay.
#[test]
fn private_files_inside_a_ticked_folder_still_stay() {
    let root = unique_temp_dir("ch-scanned-unlisted-private");
    let project = root.join("private");
    write_files(
        &project,
        &[
            "package.json",
            ".venv\\lib\\site.py",
            ".venv\\.env",
            ".venv\\token.json",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ".venv"));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES_AND_HISTORY);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 1);
    let private = check
        .kept
        .iter()
        .find(|group| group.reason == "private")
        .expect("private files are reported as kept");
    assert_eq!(private.count, 2);
    assert!(!check.folder_would_empty);
    finish_owned_test_dir(root).unwrap();
}

/// Above the limit, the check refuses in plain words, naming the folder,
/// instead of reading every file (the limit is lowered for this test).
#[test]
fn a_ticked_folder_above_the_limit_is_refused_in_plain_words() {
    let root = unique_temp_dir("ch-scanned-unlisted-limit");
    let project = root.join("big");
    let files: Vec<String> = (0..12)
        .map(|index| format!("node_modules\\pkg\\f{index}.js"))
        .collect();
    let mut names: Vec<&str> = files.iter().map(String::as_str).collect();
    names.push("package.json");
    write_files(&project, &names);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    crate::unlisted::TEST_MAX_LISTED_FILES.with(|limit| limit.set(Some(5)));
    for mode in ["backupThenDelete", "noBackup"] {
        let check = check_including(&state, &plan, mode, None, false, PACKAGES);
        let blocker = check.blocker.expect("refused");
        assert_eq!(blocker.code, "unlistedTooBig", "{mode}");
        assert_eq!(
            blocker.message,
            "node_modules holds more than 5 files, which is more than Code Hangar checks one by one at once. Nothing was deleted. Untick it, or delete a smaller folder first.",
            "{mode}"
        );
        assert!(check.preview_id.is_none());
    }
    // Unticked, the rest of the project can still be deleted.
    let rest = check_including(
        &state,
        &plan,
        "noBackup",
        None,
        false,
        UnlistedInclude::default(),
    );
    assert_eq!(rest.ready.files, 1);
    crate::unlisted::TEST_MAX_LISTED_FILES.with(|limit| limit.set(None));
    finish_owned_test_dir(root).unwrap();
}

/// Explorer's Review & clean (owner decision, 20 Nov 2026): a folder read with
/// Look at a folder without adding it is cleaned through the same circuit as a
/// project (checks, a backup, Recovery). Restoring it, even after the look was
/// swept at the next start, puts its files back and never adds it to the projects.
#[test]
fn a_temporary_look_is_cleaned_through_the_same_circuit_and_never_becomes_a_project() {
    let root = unique_dir_outside_appdata("ch-scanned-temporary-look");
    let folder = root.join("lost-folder");
    write_files(&folder, &["old.txt", "notes\\a.md"]);
    let destination = root.join("backups");
    std::fs::create_dir_all(&destination).unwrap();
    let state = app_state(&root);

    let project_id = open_temporary_look(&state, &folder);
    let plan = plan_for(&state, node_for(&state, project_id, ""));

    // Outside the projects, only "Back up, then delete" (owner decision, 20 Nov 2026).
    for refused in ["noBackup", "recycleBin"] {
        let error = mutation_delete_check_including(
            &state,
            plan.clone(),
            refused.to_string(),
            None,
            false,
            UnlistedInclude::default(),
        )
        .expect_err(refused);
        assert_eq!(error, LOOK_BACKUP_ONLY, "{refused}");
    }
    let check = check_including(
        &state,
        &plan,
        "backupThenDelete",
        None,
        false,
        UnlistedInclude::default(),
    );
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    let roots_before = crate::roots_list(&state).unwrap().len();

    let backup = crate::mutation_backup_start(
        &state,
        plan.clone(),
        destination.to_string_lossy().to_string(),
        "standard".to_string(),
        Some(true),
        false,
        enter(&state),
    )
    .unwrap();
    let moved = crate::mutation_move_start(
        &state,
        plan,
        root.join("look-recovery").to_string_lossy().to_string(),
        backup.backup_id,
        false,
        enter(&state),
    )
    .unwrap();
    assert!(!folder.join("old.txt").exists(), "{moved:?}");

    // The next start sweeps every look left behind.
    state.db().unwrap().discard_leftover_adhoc_roots().unwrap();

    let log = crate::mutation_activity_log(&state, Some(50)).unwrap();
    let held: Vec<i64> = log
        .stored_entries
        .iter()
        .filter(|entry| entry.status == "quarantined")
        .map(|entry| entry.id)
        .collect();
    assert!(!held.is_empty(), "{log:?}");
    for entry_id in held {
        let restored = crate::mutation_restore_start(&state, entry_id, enter(&state)).unwrap();
        assert_eq!(restored.outcome, "restored", "{restored:?}");
        assert_eq!(
            restored.reregistered_path, None,
            "a temporary look never becomes a project"
        );
    }
    assert!(folder.join("old.txt").is_file());
    assert!(folder.join("notes").join("a.md").is_file());
    assert_eq!(crate::roots_list(&state).unwrap().len(), roots_before);
    assert!(state
        .db()
        .unwrap()
        .project_id_for_root_path(&folder.to_string_lossy())
        .unwrap()
        .is_none());

    // Added on purpose later, the same folder is a project like any other.
    let added = scan_for_real(&state, &folder);
    assert!(!state
        .db()
        .unwrap()
        .was_temporary_look(&folder.to_string_lossy())
        .unwrap());
    let plan = plan_for(&state, node_for(&state, added, ""));
    let check = check_including(
        &state,
        &plan,
        "noBackup",
        None,
        false,
        UnlistedInclude::default(),
    );
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    finish_owned_test_dir(root).unwrap();
}

/// A temporary look never changes anything in Windows' own folders, AppData
/// included (owner decision, 20 Nov 2026); reading it is still allowed.
#[test]
fn a_temporary_look_in_appdata_is_read_but_never_changed() {
    let root = unique_temp_dir("ch-scanned-look-in-appdata");
    let folder = root.join("cache-folder");
    write_files(&folder, &["old.bin"]);
    let in_appdata = hangar_db::temporary_look_key(&folder.to_string_lossy())
        .split('\\')
        .any(|segment| segment == "appdata");
    if !in_appdata {
        // This machine's temp folder isn't under AppData: nothing to prove here.
        finish_owned_test_dir(root).unwrap();
        return;
    }
    let state = app_state(&root);
    let project_id = open_temporary_look(&state, &folder);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let error = mutation_delete_check_including(
        &state,
        plan,
        "backupThenDelete".to_string(),
        None,
        false,
        UnlistedInclude::default(),
    )
    .expect_err("AppData is refused");
    assert_eq!(error, crate::LOOK_SYSTEM_FOLDER_REFUSAL);
    assert!(folder.join("old.bin").is_file());
    finish_owned_test_dir(root).unwrap();
}

/// An added project never has Windows' own folders backed up, moved or
/// deleted (launch review, 4 Dec 2026). The plan check refuses a target that
/// is one of them before it rebuilds anything.
#[test]
fn an_added_project_never_changes_a_windows_folder() {
    let Some(system) = crate::system_folder_keys()
        .into_iter()
        .find(|key| !key.ends_with("appdata"))
    else {
        return;
    };
    let root = unique_temp_dir("ch-scanned-added-system-folder");
    let project = root.join("plain");
    write_files(&project, &["a.txt"]);
    let state = app_state(&root);
    let added = scan_for_real(&state, &project);
    let mut plan = plan_for(&state, node_for(&state, added, ""));
    plan.target.path = system;
    let error = mutation_delete_check_including(
        &state,
        plan,
        "backupThenDelete".to_string(),
        None,
        false,
        UnlistedInclude::default(),
    )
    .expect_err("a Windows folder is refused");
    assert_eq!(error, crate::ADDED_SYSTEM_FOLDER_REFUSAL);
    assert!(project.join("a.txt").is_file());
    finish_owned_test_dir(root).unwrap();
}

/// The backup's Windows question is checked by reading its facts again after
/// Yes. Read twice, they must match, or every backup and move is refused.
#[test]
fn backup_and_move_facts_read_twice_are_the_same() {
    let root = unique_temp_dir("ch-scanned-transfer-facts");
    let project = root.join("plain");
    write_files(&project, &["a.txt", "docs\\b.md"]);
    let destination = root.join("backups");
    std::fs::create_dir_all(&destination).unwrap();
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let pin = crate::pin_local_user_path(&destination.to_string_lossy()).unwrap();
    let read = || {
        crate::mutation_transfer_native_facts(
            &state,
            "backup",
            &plan,
            pin.facts().clone(),
            Some("standard".to_string()),
            Some(false),
            false,
            Some("delete".to_string()),
            UnlistedInclude::default(),
            None,
        )
        .unwrap()
    };
    let before = read();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let after = read();
    assert_eq!(before, after);
    assert_eq!(before.plan_id, plan.plan_id);
    drop(pin);
    finish_owned_test_dir(root).unwrap();
}

/// Back up, then delete with node_modules ticked: the backup (asked with the
/// same tick) covers the files inside it, and the delete takes them. Only the
/// delete's own backup accepts the tick.
#[test]
fn back_up_then_delete_covers_a_ticked_folder() {
    let root = unique_temp_dir("ch-scanned-unlisted-backup");
    let project = root.join("with-packages");
    write_files(
        &project,
        &[
            "package.json",
            "node_modules\\a\\index.js",
            "node_modules\\a\\package.json",
            "node_modules\\b\\index.js",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, "node_modules"));
    let before = check_including(&state, &plan, "backupThenDelete", None, false, PACKAGES);
    assert!(before.needs_backup);
    assert_eq!(before.ready.files, 3);
    assert!(before.folder_would_empty);

    let backup = |folder: &str, purpose: Option<&str>, include: UnlistedInclude| {
        let destination = root.join(folder);
        std::fs::create_dir_all(&destination).unwrap();
        crate::mutation_backup_start_including(
            &state,
            plan.clone(),
            destination.to_string_lossy().to_string(),
            "standard".to_string(),
            Some(true),
            false,
            enter(&state),
            purpose.map(str::to_string),
            include,
        )
    };
    let refused = backup("plain", None, PACKAGES).unwrap_err();
    assert!(refused.contains("Nothing was backed up"), "{refused}");
    // Without the tick there is nothing here to back up.
    assert!(backup("none", Some("delete"), UnlistedInclude::default()).is_err());

    let summary = backup("backup-covered", Some("delete"), PACKAGES).unwrap();
    assert_eq!(summary.item_count, 3);
    let after = check_including(
        &state,
        &plan,
        "backupThenDelete",
        Some(summary.backup_id),
        false,
        PACKAGES,
    );
    assert!(after.blocker.is_none(), "{:?}", after.blocker);
    assert_eq!(after.ready.files, 3);
    let deleted = confirm_and_start(&state, after, false);
    assert_eq!(deleted.done_files, 3, "{deleted:?}");
    assert!(!project
        .join("node_modules")
        .join("b")
        .join("index.js")
        .exists());
    assert!(project.join("package.json").exists());
    finish_owned_test_dir(root).unwrap();
}

/// CH-P1-14 (b): a ticked node_modules that holds another project Code Hangar
/// lists (registered and scanned on its own) stays whole: none of that
/// project's files join the list, and nothing in it is deleted.
#[test]
fn a_ticked_folder_holding_another_project_stays_whole() {
    let root = unique_temp_dir("ch-scanned-unlisted-nested");
    let project = root.join("outer");
    write_files(
        &project,
        &[
            "package.json",
            r"node_modules\left-pad\index.js",
            r"node_modules\tool\package.json",
            r"node_modules\tool\src\main.js",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let _inner = scan_for_real(&state, &project.join("node_modules").join("tool"));
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 1, "only package.json");
    let folder = &check.unlisted[0];
    assert_eq!(folder.path, "node_modules");
    assert!(!folder.included);
    assert_eq!(folder.kept_whole.as_deref(), Some("otherProject"));
    assert!(!check.folder_would_empty);
    let wire = serde_json::to_value(&check).unwrap();
    assert_eq!(wire["unlisted"][0]["keptWhole"], "otherProject");
    let summary = confirm_and_start(&state, check, true);
    assert_eq!(summary.done_files, 1, "{summary:?}");
    assert!(project
        .join("node_modules")
        .join("tool")
        .join("src")
        .join("main.js")
        .exists());
    assert!(project
        .join("node_modules")
        .join("left-pad")
        .join("index.js")
        .exists());
    finish_owned_test_dir(root).unwrap();
}

/// A listed PARENT project (C:\repo while reviewing C:\repo\app) holds every
/// folder of app: it never keeps app's ticked node_modules whole.
#[test]
fn a_listed_parent_project_does_not_keep_a_ticked_folder_whole() {
    let root = unique_temp_dir("ch-scanned-unlisted-parent");
    let parent = root.join("repo");
    let app = parent.join("app");
    write_files(
        &parent,
        &[
            "README.md",
            r"app\package.json",
            r"app\node_modules\left-pad\index.js",
        ],
    );
    let state = app_state(&root);
    let _parent_id = scan_for_real(&state, &parent);
    let app_id = scan_for_real(&state, &app);
    let plan = plan_for(&state, node_for(&state, app_id, ""));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    let folder = &check.unlisted[0];
    assert_eq!(folder.path, "node_modules");
    assert!(folder.included, "{folder:?}");
    assert!(folder.kept_whole.is_none(), "{folder:?}");
    // left-pad joins the list; package.json is listed by the parent too,
    // so it stays as shared (as before).
    assert_eq!(folder.eligible_files, 1);
    assert_eq!(check.ready.files, 1, "{check:#?}");
    finish_owned_test_dir(root).unwrap();
}

/// Product contract: a shared cache the scan keeps as one item
/// (`.cache`) is listed only with its own tick. Unticked it stays whole and is
/// named as a shared cache used by other programs; ticked it is listed like
/// any other ticked folder, and its files are checked and deleted like any
/// other file. Without the tick nothing about it changes.
#[test]
fn a_shared_cache_is_listed_only_with_its_own_tick() {
    let root = unique_temp_dir("ch-scanned-unlisted-cache");
    let project = root.join("cached");
    write_files(
        &project,
        &[
            "package.json",
            r".cache\pip\wheels\a.whl",
            r".cache\pip\wheels\b.whl",
            r"node_modules\a\index.js",
            r"node_modules\.cache\babel\b.json",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    // Unticked: as it always was. `.cache` stays whole and is named as a
    // shared cache; the file inside node_modules that lies in a cache stays
    // shared too.
    let unticked = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(unticked.blocker.is_none(), "{:?}", unticked.blocker);
    let cache = unticked
        .unlisted
        .iter()
        .find(|folder| folder.path == ".cache")
        .expect(".cache is reported");
    assert_eq!(cache.kept_whole.as_deref(), Some("sharedCache"));
    assert!(!cache.included);
    let wire = serde_json::to_value(&unticked).unwrap();
    assert_eq!(
        wire["unlisted"]
            .as_array()
            .unwrap()
            .iter()
            .find(|folder| folder["path"] == ".cache")
            .unwrap()["keptWhole"],
        "sharedCache"
    );
    let modules = unticked
        .unlisted
        .iter()
        .find(|folder| folder.path == "node_modules")
        .expect("node_modules is reported");
    assert!(modules.included);
    assert_eq!((modules.files, modules.eligible_files), (2, 1));
    // package.json and node_modules\a\index.js only.
    assert_eq!(unticked.ready.files, 2);
    assert!(unticked
        .kept
        .iter()
        .any(|group| group.reason == "shared" && group.count == 1));

    // Its own tick: the cache folder is listed, its files are checked one by
    // one like any other ticked folder's, and the cache file inside
    // node_modules joins them.
    let ticked = check_including(&state, &plan, "noBackup", None, false, PACKAGES_AND_CACHES);
    assert!(ticked.blocker.is_none(), "{:?}", ticked.blocker);
    let cache = ticked
        .unlisted
        .iter()
        .find(|folder| folder.path == ".cache")
        .expect(".cache is reported");
    assert!(cache.included, "{cache:?}");
    assert!(cache.kept_whole.is_none(), "{cache:?}");
    assert!(cache.inspected);
    assert_eq!((cache.files, cache.eligible_files), (2, 2));
    let modules = ticked
        .unlisted
        .iter()
        .find(|folder| folder.path == "node_modules")
        .expect("node_modules is reported");
    assert_eq!((modules.files, modules.eligible_files), (2, 2));
    // package.json, both wheels, and the two files inside node_modules.
    assert_eq!(ticked.ready.files, 5);
    assert!(!ticked
        .kept
        .iter()
        .any(|group| group.reason == "shared" && group.count > 0));
    // Checked like any other file, and the delete takes them.
    let summary = confirm_and_start(&state, ticked, true);
    assert_eq!(summary.done_files, 5, "{summary:?}");
    assert!(!project
        .join(".cache")
        .join("pip")
        .join("wheels")
        .join("a.whl")
        .exists());
    assert!(!project
        .join("node_modules")
        .join(".cache")
        .join("babel")
        .join("b.json")
        .exists());
    finish_owned_test_dir(root).unwrap();
}

/// The caches tick is bound to the exact list it checked: the ticked choice
/// the person was shown is the only one that can be confirmed. A list checked
/// without the tick has its own digest and files, and the backend refuses to
/// confirm or start either one with the other's numbers.
#[test]
fn the_caches_tick_is_bound_to_the_list_it_checked() {
    let root = unique_temp_dir("ch-scanned-unlisted-cache-binding");
    let project = root.join("cached");
    write_files(&project, &["package.json", r".cache\pip\wheels\a.whl"]);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));

    let unticked = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    let ticked = check_including(&state, &plan, "noBackup", None, false, PACKAGES_AND_CACHES);
    assert_eq!(unticked.ready.files, 1);
    assert_eq!(ticked.ready.files, 2);
    assert_ne!(unticked.digest, ticked.digest);
    // The list the backend holds is the ticked one; the same check without the
    // tick is another list and its permission is refused.
    let refused = mutation_delete_confirm(
        &state,
        unticked.preview_id.clone().unwrap(),
        unticked.digest.clone().unwrap(),
        "noBackup".to_string(),
        unticked.ready.files,
        true,
    )
    .unwrap_err();
    assert!(refused.contains("replaced by a newer one"), "{refused}");
    // And the ticked list's own count, not the other one's, is what confirms.
    let wrong_count = mutation_delete_confirm(
        &state,
        ticked.preview_id.clone().unwrap(),
        ticked.digest.clone().unwrap(),
        "noBackup".to_string(),
        unticked.ready.files,
        true,
    )
    .unwrap_err();
    assert!(
        wrong_count.contains("doesn't match the checked list"),
        "{wrong_count}"
    );
    let grant = mutation_delete_confirm(
        &state,
        ticked.preview_id.clone().unwrap(),
        ticked.digest.clone().unwrap(),
        "noBackup".to_string(),
        ticked.ready.files,
        true,
    )
    .unwrap()
    .grant;
    // The grant is bound to the ticked list's digest: another list's digest
    // starts nothing.
    let started = mutation_delete_start(
        &state,
        grant.clone(),
        ticked.preview_id.clone().unwrap(),
        unticked.digest.clone().unwrap(),
        "noBackup".to_string(),
    )
    .unwrap_err();
    assert!(started.contains("Nothing was deleted"), "{started}");
    assert!(project
        .join(".cache")
        .join("pip")
        .join("wheels")
        .join("a.whl")
        .exists());
    let summary = mutation_delete_start(
        &state,
        grant,
        ticked.preview_id.unwrap(),
        ticked.digest.unwrap(),
        "noBackup".to_string(),
    )
    .unwrap();
    assert_eq!(summary.done_files, 2, "{summary:?}");
    finish_owned_test_dir(root).unwrap();
}

// ---- Progress, Stop and limits of that listing  ----

// "Progresso e Stop na verificação, sem bloquear o catálogo enquanto lista":
// the ticked folders are listed and read without Code Hangar's list open and
// with the file-action lock held only for reading, each step shows like a
// backup's, and Stop ends the check cleanly with nothing recorded.

/// What the dialog polls, seen from another thread every few milliseconds,
/// pressing Stop (`mutation_cancel_current`) once `stop_when` says so.
struct ProgressWatch {
    done: Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<Vec<hangar_core::MutationProgress>>,
}

impl ProgressWatch {
    fn start(
        state: &AppState,
        stop_when: impl Fn(&hangar_core::MutationProgress) -> bool + Send + 'static,
    ) -> Self {
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (state, finished) = (state.clone(), done.clone());
        let thread = std::thread::spawn(move || {
            let mut seen: Vec<hangar_core::MutationProgress> = Vec::new();
            let mut pressed = false;
            while !finished.load(std::sync::atomic::Ordering::SeqCst) {
                if let Some(progress) = crate::mutation_progress_status(&state).unwrap() {
                    if !pressed && stop_when(&progress) {
                        crate::mutation_cancel_current(&state).unwrap();
                        pressed = true;
                    }
                    if seen.last() != Some(&progress) {
                        seen.push(progress);
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            seen
        });
        Self { done, thread }
    }

    fn finish(self) -> Vec<hangar_core::MutationProgress> {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        self.thread.join().unwrap()
    }
}

/// `packages` folders of `files_each` small files under `project\node_modules`,
/// written by a few threads at once.
fn node_modules_tree(project: &Path, packages: usize, files_each: usize) {
    let packages: Vec<PathBuf> = (0..packages)
        .map(|package| {
            project
                .join("node_modules")
                .join(format!("pkg{package:03}"))
        })
        .collect();
    std::thread::scope(|scope| {
        for chunk in packages.chunks(packages.len().div_ceil(8).max(1)) {
            scope.spawn(move || {
                for folder in chunk {
                    std::fs::create_dir_all(folder).unwrap();
                    for file in 0..files_each {
                        std::fs::write(
                            folder.join(format!("f{file:03}.js")),
                            b"module.exports = 1;\n",
                        )
                        .unwrap();
                    }
                }
            });
        }
    });
}

fn assert_stopped(state: &AppState, check: &DeleteCheck) {
    let blocker = check.blocker.as_ref().expect("stopped");
    assert_eq!(blocker.code, "stopped", "{}", blocker.message);
    assert_eq!(blocker.message, "Stopped. Nothing was checked or deleted.");
    assert!(check.preview_id.is_none() && check.digest.is_none());
    assert_eq!(check.ready, DeleteReady::default());
    assert!(!state.review_delete.holds_list(), "nothing is recorded");
    assert!(
        crate::mutation_progress_status(state).unwrap().is_none(),
        "the progress slot is free again"
    );
}

/// What the dialog shows at one moment, read on the listing's own thread.
type Shown = Arc<Mutex<Option<hangar_core::MutationProgress>>>;

/// Presses Stop (`mutation_cancel_current`, as the dialog does) right before
/// the `nth` folder of the ticked folders is listed, after reading what the
/// dialog shows then. Deterministic: it runs on the listing's own thread.
fn stop_before_listing_folder(state: &AppState, nth: usize) -> Shown {
    let shown: Shown = Arc::new(Mutex::new(None));
    let (state, seen) = (state.clone(), shown.clone());
    let mut folders = 0usize;
    crate::unlisted::TEST_BEFORE_LISTING.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_: &Path| {
            folders += 1;
            if folders == nth {
                *seen.lock().unwrap() = crate::mutation_progress_status(&state).unwrap();
                crate::mutation_cancel_current(&state).unwrap();
            }
        }))
    });
    shown
}

/// Presses Stop right before the file after the first `nth` read is read.
fn stop_before_reading_file(state: &AppState, nth: u64) -> Shown {
    let shown: Shown = Arc::new(Mutex::new(None));
    let (state, seen) = (state.clone(), shown.clone());
    crate::unlisted::TEST_BEFORE_READING.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |read: u64| {
            if read == nth {
                *seen.lock().unwrap() = crate::mutation_progress_status(&state).unwrap();
                crate::mutation_cancel_current(&state).unwrap();
            }
        }))
    });
    shown
}

fn clear_listing_hooks() {
    crate::unlisted::TEST_BEFORE_LISTING.with(|hook| *hook.borrow_mut() = None);
    crate::unlisted::TEST_BEFORE_READING.with(|hook| *hook.borrow_mut() = None);
    crate::unlisted::TEST_AFTER_WALK.with(|hook| *hook.borrow_mut() = None);
}

/// What a scan does to Code Hangar's list: the file-action lock for reading,
/// then a change saved (a table of its own here, which no check reads).
fn save_like_a_scan(state: &AppState) -> Result<(), String> {
    let Ok(_reading) = state.inventory_mutation_gate.try_read() else {
        return Err("the file-action lock was held for writing".to_string());
    };
    state
        .db()?
        .with_recovery_writer(|conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS lock_probe(n INTEGER);
                 INSERT INTO lock_probe(n) VALUES (1);",
            )?;
            Ok(())
        })
        .map_err(|error| error.to_string())
}

/// In the middle of the listing (right before its first folder is listed),
/// another thread does what a scan does and the listing waits for it to
/// finish: `Some(Ok(()))` once that change was saved while the listing ran.
fn save_while_listing(state: &AppState) -> Arc<Mutex<Option<Result<(), String>>>> {
    let outcome: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
    let (probe, seen) = (state.clone(), outcome.clone());
    crate::unlisted::TEST_BEFORE_LISTING.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_: &Path| {
            if seen.lock().unwrap().is_some() {
                return;
            }
            let probe = probe.clone();
            let saved = std::thread::spawn(move || save_like_a_scan(&probe));
            let started = Instant::now();
            while !saved.is_finished() && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
            *seen.lock().unwrap() = Some(if saved.is_finished() {
                saved.join().unwrap()
            } else {
                Err("the change waited for the listing to end".to_string())
            });
        }))
    });
    outcome
}

fn lock_probes_saved(state: &AppState) -> i64 {
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM lock_probe", [], |row| row.get(0))?)
        })
        .unwrap()
}

/// The phases seen, each once, in order.
fn phases(seen: &[hangar_core::MutationProgress]) -> Vec<&str> {
    seen.iter().fold(Vec::new(), |mut phases, progress| {
        if phases.last() != Some(&progress.phase.as_str()) {
            phases.push(progress.phase.as_str());
        }
        phases
    })
}

/// A ticked node_modules of `packages` × `files_each` small files (made here,
/// removed at the end), checked the way the Delete dialog checks it:
/// - stopped while listing and while reading each file (Stop pressed on the
///   listing's own thread, so exactly then), and while the list is made (each
///   file read again): nothing is recorded, nothing read after the stop;
/// - counted before a backup (listed, not read);
/// - checked to the end while another thread saves to Code Hangar's list the
///   way a scan does: the progress shows "Listing node_modules… n files",
///   "Checking files… n of total" and the second read, in that order, and
///   confirm binds the recorded list.
///
/// Timings print with --nocapture.
fn check_a_big_node_modules(label: &str, packages: usize, files_each: usize) {
    let files = (packages * files_each) as u64;
    let root = unique_temp_dir(&format!("ch-scanned-unlisted-{label}"));
    let project = root.join("big");
    write_files(&project, &["package.json"]);
    let started = Instant::now();
    node_modules_tree(&project, packages, files_each);
    eprintln!("{label}: made {files} files in {:?}", started.elapsed());
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let run = |mode: &str, stop_when: fn(&hangar_core::MutationProgress) -> bool| {
        let watch = ProgressWatch::start(&state, stop_when);
        let started = Instant::now();
        let check = check_including(&state, &plan, mode, None, false, PACKAGES);
        let took = started.elapsed();
        (check, watch.finish(), took)
    };
    let inspected = || crate::unlisted::TEST_INSPECTED.with(std::cell::Cell::get);

    // Stop while listing: right before the middle package folder is listed.
    let shown = stop_before_listing_folder(&state, packages / 2 + 1);
    crate::unlisted::TEST_INSPECTED.with(|count| count.set(0));
    let (check, _, took) = run("noBackup", |_| false);
    clear_listing_hooks();
    eprintln!("{label}: stopped while listing after {took:?}");
    assert_stopped(&state, &check);
    let shown = shown.lock().unwrap().clone().expect("shown while listing");
    assert_eq!(
        (shown.phase.as_str(), shown.current.as_str()),
        ("listing", "node_modules")
    );
    assert_eq!(inspected(), 0, "nothing is read after a stop while listing");

    // Stop while reading each file: right before the one after a third.
    let shown = stop_before_reading_file(&state, files / 3);
    crate::unlisted::TEST_INSPECTED.with(|count| count.set(0));
    let (check, _, took) = run("noBackup", |_| false);
    clear_listing_hooks();
    eprintln!("{label}: stopped while checking after {took:?}");
    assert_stopped(&state, &check);
    let shown = shown.lock().unwrap().clone().expect("shown while checking");
    assert_eq!(
        (shown.phase.as_str(), shown.total_items),
        ("checking", files)
    );
    assert_eq!(
        inspected(),
        files / 3 + 1,
        "only the file being read when Stop came is read after it"
    );

    // Stop while the list is made (every file read again, in the engine).
    let (check, seen, took) = run("noBackup", |progress| {
        progress.phase == "rechecking" && progress.done_items >= 10
    });
    eprintln!("{label}: stopped while rechecking after {took:?}");
    assert_stopped(&state, &check);
    assert!(seen
        .iter()
        .any(|progress| progress.phase == "rechecking" && progress.total_items == files + 1));

    // Counts only (Back up, then delete before its backup): listed, not read.
    crate::unlisted::TEST_INSPECTED.with(|count| count.set(0));
    let (check, seen, took) = run("backupThenDelete", |_| false);
    eprintln!("{label}: counts only in {took:?}");
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert!(check.needs_backup);
    assert_eq!(check.ready.files, files + 1);
    assert_eq!(inspected(), 0);
    assert!(seen.iter().all(|progress| progress.phase != "rechecking"));

    // The whole check, while another thread saves to Code Hangar's list.
    let saved = save_while_listing(&state);
    let (check, seen, took) = run("noBackup", |_| false);
    clear_listing_hooks();
    eprintln!("{label}: whole check in {took:?}");
    assert_eq!(*saved.lock().unwrap(), Some(Ok(())));
    assert_eq!(lock_probes_saved(&state), 1);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, files + 1, "every file and package.json");
    assert!(check.preview_id.is_some() && state.review_delete.holds_list());
    let modules = &check.unlisted[0];
    assert!(modules.included && modules.inspected);
    assert_eq!((modules.files, modules.eligible_files), (files, files));
    assert_eq!(
        phases(&seen),
        ["listing", "checking", "rechecking"],
        "{seen:?}"
    );
    assert!(seen
        .iter()
        .any(|progress| progress.phase == "listing" && progress.current == "node_modules"));
    let checking: Vec<u64> = seen
        .iter()
        .filter(|progress| progress.phase == "checking")
        .map(|progress| progress.done_items)
        .collect();
    assert!(checking.len() > 2, "{checking:?}");
    assert!(checking.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(seen
        .iter()
        .any(|progress| progress.phase == "checking" && progress.total_items == files));
    assert!(seen
        .iter()
        .any(|progress| progress.phase == "rechecking" && progress.total_items == files + 1));
    assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    // The list it recorded is the one confirm binds.
    let grant = mutation_delete_confirm(
        &state,
        check.preview_id.clone().unwrap(),
        check.digest.clone().unwrap(),
        "noBackup".to_string(),
        check.ready.files,
        true,
    );
    assert!(grant.is_ok(), "{grant:?}");

    // The generated tree goes; Code Hangar's own data folder may still be
    // open, like in the other tests here.
    let started = Instant::now();
    std::fs::remove_dir_all(&project).unwrap();
    eprintln!("{label}: removed in {:?}", started.elapsed());
    drop(state);
    finish_owned_test_dir(root).unwrap();
}

/// Owner decision of 2026-09-26 (progress and Stop, the list free while
/// listing), at a size the normal test lanes run every time: 3,000 files.
#[test]
fn a_big_node_modules_is_checked_with_progress_and_stops_cleanly() {
    check_a_big_node_modules("3k", 30, 100);
}

/// The same at 60,000 files, for timings; it takes minutes, so the normal
/// lanes skip it. Run it with (from PowerShell, as the other cargo runs):
///
/// `cargo test --offline --locked -p hangar-api --no-default-features --features mutation --lib -- --ignored perf_a_60000_file_node_modules --nocapture`
#[test]
#[ignore = "perf: about 2 minutes; run it on demand (see its doc comment)"]
fn perf_a_60000_file_node_modules_is_checked_with_progress_and_stops_cleanly() {
    check_a_big_node_modules("60k", 600, 100);
}

/// What a backup stopped before its first copy answers.
const BACKUP_STOPPED_BEFORE_COPYING: &str = "operation cancelled: You stopped the backup before anything was copied. Nothing was copied, and your originals stay where they are.";

/// "Back up, then delete" with node_modules ticked: its files are listed and
/// read before anything is copied, with the file-action lock held only for
/// reading (a scan can save meanwhile) and the check's progress and Stop.
/// Stopped then, nothing is copied and nothing recorded. Unstopped, the
/// backup covers every file, and the check after it can take them all.
#[test]
fn back_up_then_delete_lists_ticked_folders_outside_the_lock_with_progress_and_stop() {
    const FILES: u64 = 1_000;
    let root = unique_temp_dir("ch-scanned-unlisted-backup-progress");
    let project = root.join("with-packages");
    write_files(&project, &["package.json"]);
    node_modules_tree(&project, 10, 100);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let backups = || -> i64 {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                Ok(conn.query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))?)
            })
            .unwrap()
    };
    let backup = |folder: &str| {
        let destination = root.join(folder);
        std::fs::create_dir_all(&destination).unwrap();
        let result = crate::mutation_backup_start_including(
            &state,
            plan.clone(),
            destination.to_string_lossy().to_string(),
            "standard".to_string(),
            Some(true),
            false,
            enter(&state),
            Some("delete".to_string()),
            PACKAGES,
        );
        (destination, result)
    };
    let nothing_copied = |destination: &Path, error: String| {
        assert_eq!(error, BACKUP_STOPPED_BEFORE_COPYING);
        assert!(
            std::fs::read_dir(destination).unwrap().next().is_none(),
            "nothing is copied"
        );
        assert_eq!(backups(), 0, "nothing is recorded");
        assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    };

    // Stopped while listing.
    let shown = stop_before_listing_folder(&state, 5);
    let (destination, result) = backup("stopped-listing");
    clear_listing_hooks();
    nothing_copied(&destination, result.unwrap_err());
    let shown = shown.lock().unwrap().clone().expect("shown while listing");
    assert_eq!(
        (shown.phase.as_str(), shown.current.as_str()),
        ("listing", "node_modules")
    );

    // Stopped while reading each file.
    let shown = stop_before_reading_file(&state, 300);
    let (destination, result) = backup("stopped-reading");
    clear_listing_hooks();
    nothing_copied(&destination, result.unwrap_err());
    let shown = shown.lock().unwrap().clone().expect("shown while checking");
    assert_eq!(
        (shown.phase.as_str(), shown.total_items),
        ("checking", FILES)
    );

    // Unstopped, while another thread saves to Code Hangar's list.
    let saved = save_while_listing(&state);
    let watch = ProgressWatch::start(&state, |_| false);
    let (_, result) = backup("made");
    let seen = watch.finish();
    clear_listing_hooks();
    assert_eq!(*saved.lock().unwrap(), Some(Ok(())));
    assert_eq!(lock_probes_saved(&state), 1);
    let summary = result.unwrap();
    assert!(summary.verified);
    assert_eq!(summary.item_count, FILES + 1);
    assert_eq!(phases(&seen), ["listing", "checking", "backup"], "{seen:?}");
    assert_eq!(backups(), 1);
    let after = check_including(
        &state,
        &plan,
        "backupThenDelete",
        Some(summary.backup_id),
        false,
        PACKAGES,
    );
    assert!(after.blocker.is_none(), "{:?}", after.blocker);
    assert_eq!(after.ready.files, FILES + 1);
    std::fs::remove_dir_all(&project).unwrap();
    drop(state);
    finish_owned_test_dir(root).unwrap();
}

/// Follow-up of 2026-09-26: files private by their name (`.env.local`,
/// `.npmrc`, `id_rsa_github`, `docker.env`) found in a ticked folder, which
/// the scan never listed, stay at the check, the confirm and the start.
#[test]
fn files_private_by_name_in_a_ticked_folder_stay_through_the_delete() {
    let root = unique_temp_dir("ch-scanned-unlisted-private-names");
    let project = root.join("names");
    let private = [
        r"node_modules\a\.env.local",
        r"node_modules\.npmrc",
        r"node_modules\b\id_rsa_github",
        r"node_modules\b\docker.env",
    ];
    let mut names = vec!["package.json", r"node_modules\a\index.js"];
    names.extend(private);
    write_files(&project, &names);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 2, "package.json and index.js");
    let kept = check
        .kept
        .iter()
        .find(|group| group.reason == "private")
        .expect("kept as private");
    assert_eq!(kept.count, 4);
    let summary = confirm_and_start(&state, check, true);
    assert_eq!(summary.done_files, 2, "{summary:?}");
    for name in private {
        assert!(project.join(name).exists(), "{name} stays");
    }
    assert!(!project.join(r"node_modules\a\index.js").exists());
    finish_owned_test_dir(root).unwrap();
}

/// A scan that starts while the ticked folders are read holds the lock for
/// reading: the check waits for it before recording its list. Stop while it
/// waits records nothing.
#[test]
fn a_check_waits_for_a_scan_that_started_meanwhile_and_stop_still_works() {
    let root = unique_temp_dir("ch-scanned-unlisted-wait");
    let project = root.join("wait");
    write_files(&project, &["package.json", r"node_modules\a\index.js"]);
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));

    // Holds the lock for reading, as a scan does, from the end of the
    // listing; `stop` presses Stop while it holds it.
    let scan_meanwhile = |stop: bool| {
        let scanner = state.clone();
        crate::unlisted::TEST_AFTER_WALK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let scanner = scanner.clone();
                let (held, holding) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _reading = scanner.inventory_mutation_gate.read().unwrap();
                    let _ = held.send(());
                    std::thread::sleep(Duration::from_millis(300));
                    if stop {
                        crate::mutation_cancel_current(&scanner).unwrap();
                        std::thread::sleep(Duration::from_millis(300));
                    }
                });
                holding
                    .recv_timeout(Duration::from_secs(10))
                    .expect("a scan can start while the ticked folders are read");
            }))
        });
    };

    scan_meanwhile(false);
    let started = Instant::now();
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert!(state.review_delete.holds_list());
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "recorded only once the scan let go"
    );

    scan_meanwhile(true);
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    crate::unlisted::TEST_AFTER_WALK.with(|hook| *hook.borrow_mut() = None);
    assert_stopped(&state, &check);
    finish_owned_test_dir(root).unwrap();
}

/// With the ticked folders, more files than one delete takes: refused once
/// listed, before any file is read, and the choice stays on screen
/// (`unlistedTooBig`). Unticked, the rest can still be deleted.
#[test]
fn a_ticked_folder_with_more_files_than_one_delete_takes_is_refused_before_reading() {
    let root = unique_temp_dir("ch-scanned-unlisted-too-many");
    let project = root.join("many");
    write_files(
        &project,
        &[
            "package.json",
            r"node_modules\a\1.js",
            r"node_modules\a\2.js",
            r"node_modules\a\3.js",
            r"node_modules\a\4.js",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    TEST_MAX_DELETE_OBJECTS.with(|most| most.set(Some(4)));
    crate::unlisted::TEST_INSPECTED.with(|count| count.set(0));
    for mode in ["backupThenDelete", "noBackup"] {
        let check = check_including(&state, &plan, mode, None, false, PACKAGES);
        let blocker = check.blocker.expect("refused");
        assert_eq!(blocker.code, "unlistedTooBig", "{mode}");
        assert_eq!(
            blocker.message,
            "With node_modules included, this list would have more than 4 files, which is more than Code Hangar deletes at once. Nothing was deleted. Untick it, or delete a smaller folder first.",
            "{mode}"
        );
    }
    let read = crate::unlisted::TEST_INSPECTED.with(std::cell::Cell::get);
    let rest = check_including(
        &state,
        &plan,
        "noBackup",
        None,
        false,
        UnlistedInclude::default(),
    );
    TEST_MAX_DELETE_OBJECTS.with(|most| most.set(None));
    assert_eq!(read, 0, "no file in node_modules was read");
    assert_eq!(rest.ready.files, 1);
    assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    finish_owned_test_dir(root).unwrap();
}

// ---- What changes while the lock is let go (adversarial review of 26 Sep 2026) ----
//
// A check or a backup that lists ticked folders holds the file-action lock
// only for reading while it lists, and takes it for writing again before it
// records or copies anything. Whatever changed meanwhile refuses it then, and
// confirm and start read the other projects' roots again.

/// Runs `change` once, on the listing's own thread, once every ticked folder
/// was walked: what a scan (or another window) can save while the lock is
/// held only for reading.
fn while_listing(change: impl FnOnce() + 'static) {
    let mut change = Some(change);
    crate::unlisted::TEST_AFTER_WALK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            if let Some(change) = change.take() {
                change();
            }
        }))
    });
}

/// A scan saving a new size for the file named `name`: the plan changes.
fn resize_in_list(state: &AppState, name: &str, by: i64) {
    let changed = state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            Ok(conn.execute(
                "UPDATE node SET size_apparent = size_apparent + ?2 WHERE kind = 'file' AND name = ?1",
                params![name, by],
            )?)
        })
        .unwrap();
    assert_eq!(changed, 1, "{name} is in Code Hangar's list once");
}

/// Another project added to Code Hangar's list at `root`, recorded the way
/// adding a project folder records it (its links checked, not scanned yet).
/// The project's id.
fn add_project(state: &AppState, root: &Path) -> i64 {
    let path = crate::normalize_root_path(root.to_string_lossy().to_string()).unwrap();
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            let at = "2026-09-26T00:00:00Z";
            conn.execute(
                "INSERT INTO node(kind, path, name, first_seen_at, last_seen_at, present)
                 VALUES('project', ?1, ?2, ?3, ?3, 1)",
                params![path, last_segment(root), at],
            )?;
            let id = conn.last_insert_rowid();
            for family in ["markdown", "workflow"] {
                conn.execute(
                    "INSERT INTO relationship_index_state(
                       project_id, family, schema_version, state, built_at, error
                     ) VALUES(?1, ?2, 2, 'ready', ?3, NULL)",
                    params![id, family, at],
                )?;
            }
            Ok(id)
        })
        .unwrap()
}

fn remove_project(state: &AppState, id: i64) {
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            conn.execute(
                "DELETE FROM relationship_index_state WHERE project_id = ?1",
                params![id],
            )?;
            conn.execute("DELETE FROM node WHERE id = ?1", params![id])?;
            Ok(())
        })
        .unwrap();
}

/// The plan is still the one Code Hangar has on record (start checks it
/// before anything else), so a refusal came from somewhere else.
fn plan_still_current(state: &AppState, plan: &OperationPlan) -> bool {
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| Ok(crate::fresh_plan_checked(conn, plan).is_ok()))
        .unwrap()
}

fn backup_count(state: &AppState) -> i64 {
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            Ok(conn.query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))?)
        })
        .unwrap()
}

/// A scanned project of three files: readme.md, and two packages in
/// node_modules. The folder holding it, the project, its state and its plan.
fn packages_project(name: &str) -> (PathBuf, PathBuf, AppState, OperationPlan) {
    let root = unique_temp_dir(name);
    let project = root.join("packages");
    write_files(
        &project,
        &[
            "readme.md",
            r"node_modules\a\index.js",
            r"node_modules\b\index.js",
        ],
    );
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let plan = plan_for(&state, node_for(&state, project_id, ""));
    (root, project, state, plan)
}

/// Step 3 of a check that lists ticked folders: a scan saved a change to the
/// plan's own files while the folders were listed, or another project was
/// added then (the plan itself unchanged). Either way the check refuses as
/// out of date and records nothing; unchanged, the same check records.
#[test]
fn a_check_records_nothing_when_the_plan_or_the_projects_changed_while_it_listed() {
    let (root, project, state, plan) = packages_project("ch-scanned-unlisted-step-three");
    let refused = |check: &DeleteCheck| {
        let blocker = check.blocker.as_ref().expect("refused");
        assert_eq!(blocker.code, "outOfDate", "{}", blocker.message);
        assert!(check.preview_id.is_none() && check.digest.is_none());
        assert!(!state.review_delete.holds_list(), "nothing is recorded");
        assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    };

    let scanner = state.clone();
    while_listing(move || resize_in_list(&scanner, "readme.md", 1));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    clear_listing_hooks();
    refused(&check);
    assert!(!plan_still_current(&state, &plan));
    resize_in_list(&state, "readme.md", -1);
    assert!(plan_still_current(&state, &plan));

    let (adder, inner) = (state.clone(), project.join("node_modules").join("b"));
    let added: Arc<Mutex<Option<i64>>> = Arc::new(Mutex::new(None));
    let seen = added.clone();
    while_listing(move || *seen.lock().unwrap() = Some(add_project(&adder, &inner)));
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    clear_listing_hooks();
    refused(&check);
    assert!(
        plan_still_current(&state, &plan),
        "the other projects' roots refused it"
    );
    let inner_project = added.lock().unwrap().expect("added while listing");
    remove_project(&state, inner_project);

    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 3);
    assert!(state.review_delete.holds_list());
    finish_owned_test_dir(root).unwrap();
}

/// The same for "Back up, then delete" with node_modules ticked: a change to
/// the plan's own files, or another project added, while the folders were
/// listed refuses the backup once it has the lock again. Nothing is copied
/// and no backup is recorded; unchanged, the backup is made.
#[test]
fn back_up_then_delete_copies_nothing_when_the_plan_or_the_projects_changed_while_it_listed() {
    let (root, project, state, plan) = packages_project("ch-scanned-unlisted-backup-step-three");
    let backup = |folder: &str| {
        let destination = root.join(folder);
        std::fs::create_dir_all(&destination).unwrap();
        let result = crate::mutation_backup_start_including(
            &state,
            plan.clone(),
            destination.to_string_lossy().to_string(),
            "standard".to_string(),
            Some(true),
            false,
            enter(&state),
            Some("delete".to_string()),
            PACKAGES,
        );
        (destination, result)
    };
    let nothing_copied = |destination: &Path| {
        assert!(
            std::fs::read_dir(destination).unwrap().next().is_none(),
            "nothing is copied"
        );
        assert_eq!(backup_count(&state), 0, "nothing is recorded");
        assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    };

    let scanner = state.clone();
    while_listing(move || resize_in_list(&scanner, "readme.md", 1));
    let (destination, result) = backup("plan-changed");
    clear_listing_hooks();
    let refused = result.unwrap_err();
    assert!(
        refused.contains("Files changed since the cleanup check"),
        "{refused}"
    );
    nothing_copied(&destination);
    resize_in_list(&state, "readme.md", -1);

    let (adder, inner) = (state.clone(), project.join("node_modules").join("b"));
    let added: Arc<Mutex<Option<i64>>> = Arc::new(Mutex::new(None));
    let seen = added.clone();
    while_listing(move || *seen.lock().unwrap() = Some(add_project(&adder, &inner)));
    let (destination, result) = backup("project-added");
    clear_listing_hooks();
    assert_eq!(result.unwrap_err(), PLAN_CHANGED_BEFORE_BACKUP);
    nothing_copied(&destination);
    assert!(plan_still_current(&state, &plan));
    let inner_project = added.lock().unwrap().expect("added while listing");
    remove_project(&state, inner_project);

    let (_, result) = backup("made");
    assert_eq!(result.unwrap().item_count, 3);
    assert_eq!(backup_count(&state), 1);
    finish_owned_test_dir(root).unwrap();
}

/// "Back up, then delete" lets the file-action lock go while it lists the
/// ticked folders, so a start over can be saved before it takes the lock
/// again (Start over takes it for writing, so only then; the test saves the
/// request while the folders are listed). Under the lock again the backup
/// refuses, as a check's step 3 does, and copies and records nothing.
#[test]
fn back_up_then_delete_refuses_a_start_over_saved_while_it_listed() {
    let (root, _project, state, plan) = packages_project("ch-scanned-unlisted-backup-start-over");
    let request = hangar_db::reset_sentinel_path(state.db_path());
    let saved = request.clone();
    while_listing(move || std::fs::write(&saved, "erase\n").unwrap());
    let destination = root.join("backup");
    std::fs::create_dir_all(&destination).unwrap();
    let result = crate::mutation_backup_start_including(
        &state,
        plan,
        destination.to_string_lossy().to_string(),
        "standard".to_string(),
        Some(true),
        false,
        enter(&state),
        Some("delete".to_string()),
        PACKAGES,
    );
    clear_listing_hooks();
    std::fs::remove_file(&request).unwrap();
    assert_eq!(
        result.map(|summary| summary.item_count),
        Err(crate::start_over::WAITING_FOR_RESTART.to_string())
    );
    assert!(
        std::fs::read_dir(&destination).unwrap().next().is_none(),
        "nothing is copied"
    );
    assert_eq!(backup_count(&state), 0, "nothing is recorded");
    assert!(crate::mutation_progress_status(&state).unwrap().is_none());
    finish_owned_test_dir(root).unwrap();
}

/// Confirm and start read the other projects' roots again for a list that
/// took files from ticked folders: a project added since inside node_modules
/// (the check would keep node_modules whole now) refuses both, and nothing is
/// deleted. A project added anywhere else changes nothing, and once the one
/// inside is gone the same grant deletes the list.
#[test]
fn confirm_and_start_refuse_a_project_added_since_the_check_inside_a_ticked_folder() {
    let (root, project, state, plan) = packages_project("ch-scanned-unlisted-roots-again");
    let elsewhere = root.join("elsewhere");
    write_files(&elsewhere, &["readme.md"]);
    let check = check_including(&state, &plan, "noBackup", None, false, PACKAGES);
    assert!(check.blocker.is_none(), "{:?}", check.blocker);
    assert_eq!(check.ready.files, 3);
    let preview_id = check.preview_id.clone().unwrap();
    let digest = check.digest.clone().unwrap();
    let confirm = || {
        mutation_delete_confirm(
            &state,
            preview_id.clone(),
            digest.clone(),
            "noBackup".to_string(),
            3,
            true,
        )
    };
    let start = |grant: &str| {
        mutation_delete_start(
            &state,
            grant.to_string(),
            preview_id.clone(),
            digest.clone(),
            "noBackup".to_string(),
        )
    };

    // A project added elsewhere: the list still stands.
    add_project(&state, &elsewhere);
    let grant = confirm().unwrap().grant;
    // A project added inside node_modules: refused, and nothing is deleted.
    let inside = add_project(&state, &project.join("node_modules").join("a"));
    assert!(plan_still_current(&state, &plan), "only the roots changed");
    assert_eq!(start(&grant).unwrap_err(), PROJECT_ADDED_OVER_LIST);
    assert_eq!(confirm().unwrap_err(), PROJECT_ADDED_OVER_LIST);
    for file in [
        "readme.md",
        r"node_modules\a\index.js",
        r"node_modules\b\index.js",
    ] {
        assert!(project.join(file).exists(), "{file} stays");
    }
    // Gone again: the same grant deletes the list.
    remove_project(&state, inside);
    let summary = start(&grant).unwrap();
    assert_eq!(summary.done_files, 3, "{summary:?}");
    assert!(!project.join(r"node_modules\a\index.js").exists());
    finish_owned_test_dir(root).unwrap();
}

/// Live walk of 2026-10-20, rebuilt on a project the real scanner recorded:
///
/// - moving the subfolder `acltest` of the project `live-walk` to a recovery
///   folder and restoring it said "The project folder …\acltest is back in
///   your projects" and added a nested project "acltest" (projects 1 → 2).
///   A restored subfolder is files of its project again, nothing more; the
///   move records nothing as a project either.
/// - Past actions showed "Moved to a recovery folder · 0 B" for the move: the
///   only size it carried was the space freed, which a same-drive move (a
///   rename) never frees. It now also carries what it moved.
/// - Recovery counted one page of entries as if it were all of them. The log
///   now carries the totals on every page.
#[test]
fn a_restored_subfolder_stays_files_of_its_project_and_the_counts_add_up() {
    let root = unique_temp_dir("ch-scanned-subfolder-restore");
    let project = root.join("live-walk");
    let moved_files = [r"acltest\a.txt", r"acltest\inner\b.txt", r"acltest\c.txt"];
    write_files(&project, &["readme.md"]);
    write_files(&project, &moved_files);
    let moved_bytes: u64 = moved_files
        .iter()
        .map(|file| std::fs::metadata(project.join(file)).unwrap().len())
        .sum();
    let state = app_state(&root);
    let project_id = scan_for_real(&state, &project);
    let roots_before = crate::roots_list(&state).unwrap().len();
    let plan = plan_for(&state, node_for(&state, project_id, "acltest"));
    assert_eq!(plan.target.kind, "directory", "a subfolder, not a project");

    let backup = crate::mutation_backup_start(
        &state,
        plan.clone(),
        root.join("walk-backups").to_string_lossy().to_string(),
        "standard".to_string(),
        Some(true),
        false,
        enter(&state),
    )
    .unwrap();
    let moved = crate::mutation_move_start(
        &state,
        plan,
        root.join("walk-recovery").to_string_lossy().to_string(),
        backup.backup_id,
        false,
        enter(&state),
    )
    .unwrap();
    assert!(!project.join("acltest").exists(), "{moved:?}");
    assert_eq!(crate::roots_list(&state).unwrap().len(), roots_before);

    let log = crate::mutation_activity_log(&state, Some(50)).unwrap();
    let operation = log
        .operations
        .iter()
        .find(|operation| operation.kind == "quarantine")
        .expect("the move is in Past actions");
    assert_eq!(operation.recovered_bytes, Some(0), "a rename frees nothing");
    assert_eq!(operation.done_item_bytes, Some(moved_bytes));
    assert_eq!(log.restorable_entries_total, 3);
    assert_eq!(log.stored_entries_total, 3);
    // A page shorter than the list still carries the totals.
    let page = crate::mutation_activity_log_page(&state, Some(2), None).unwrap();
    assert_eq!(page.stored_entries.len(), 2);
    assert!(page.stored_entries_next_before_id.is_some());
    assert_eq!(page.restorable_entries_total, 3);
    assert_eq!(page.stored_entries_total, 3);

    let held: Vec<i64> = log
        .stored_entries
        .iter()
        .filter(|entry| entry.status == "quarantined")
        .map(|entry| entry.id)
        .collect();
    assert_eq!(held.len(), 3);
    for (done, entry_id) in held.into_iter().enumerate() {
        let restored = crate::mutation_restore_start(&state, entry_id, enter(&state)).unwrap();
        assert_eq!(restored.outcome, "restored", "{restored:?}");
        assert_eq!(
            restored.reregistered_path, None,
            "a subfolder is never put on the list as a project"
        );
        assert_eq!(restored.reregistered_root_id, None);
        let after = crate::mutation_activity_log(&state, Some(50)).unwrap();
        assert_eq!(after.restorable_entries_total, 2 - done as u64);
        assert_eq!(
            after.stored_entries_total, 3,
            "restored entries stay listed"
        );
    }
    for file in moved_files {
        assert!(project.join(file).is_file(), "{file} is back");
    }
    assert_eq!(crate::roots_list(&state).unwrap().len(), roots_before);
    assert!(state
        .db()
        .unwrap()
        .project_id_for_root_path(&project.join("acltest").to_string_lossy())
        .unwrap()
        .is_none());
    finish_owned_test_dir(root).unwrap();
}
