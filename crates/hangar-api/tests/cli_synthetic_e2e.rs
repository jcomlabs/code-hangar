#![cfg(all(windows, feature = "synthetic_cli_e2e", debug_assertions))]

#[cfg(test)]
extern crate hangar_test_fixtures as _;

use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use hangar_api::{
    agent_request_resolve, agent_requests_pending, prepare_private_app_storage,
    set_mcp_full_control_enabled, start_desktop_local_automation, startup_status, AppState,
    ResolveInputs,
};
use hangar_db::{Db, DbError};
use rusqlite::params;
use serde_json::Value;

const APPDATA_OVERRIDE_ENV: &str = "CODE_HANGAR_CLI_SYNTHETIC_E2E_APPDATA";
const CREDENTIAL_NAME: &str = "synthetic-e2e-credential";
const PROJECT_ID: i64 = 90_000;
const NODE_ID: i64 = 90_001;

#[test]
fn cli_wrapper_subprocess_inspects_and_queues_without_touching_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let roaming = temp.path().join("synthetic-roaming");
    let app_root = roaming.join("local.codehangar.desktop");
    std::fs::create_dir_all(&app_root).unwrap();
    let credential_path = app_root.join(CREDENTIAL_NAME);
    // The hardening pass gives this persistent placeholder the exact private
    // file DACL. Each child wipes and truncates it after a single read.
    std::fs::write(&credential_path, []).unwrap();
    let app_data = prepare_private_app_storage(&app_root).unwrap();

    let project_dir = temp.path().join("synthetic-project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let source = project_dir.join("artifact.md");
    let original = "# Synthetic proof\n\nThese exact Markdown bytes must remain unchanged.\n";
    std::fs::write(&source, original).unwrap();
    let db_path = app_root.join("codehangar.sqlite3");
    let db = Db::open(&db_path).unwrap();
    insert_mutation_fixture_project(&db, &project_dir, &source);
    // Complete the already-known maintenance work on this temporary fixture so
    // the transport proof has deterministic latency. `AppState::open` still runs
    // the real bounded pass, in its production order before `ready`; this only
    // makes that second pass a no-op and does not weaken the client's
    // response deadline.
    db.run_startup_maintenance().unwrap();

    let state = AppState::open(&db_path).unwrap();
    wait_until_ready(&state);
    let _session = start_desktop_local_automation(&state, &app_data).unwrap();
    set_mcp_full_control_enabled(&state, true).unwrap();
    let token = "synthetic-cli-e2e-token-that-never-leaves-this-temporary-test";
    let agent = db
        .automation_register(
            "Code Hangar CLI [default]",
            blake3::hash(token.as_bytes()).to_hex().as_ref(),
            &[
                "read_structure".to_string(),
                "read_body".to_string(),
                "read_graph".to_string(),
                "build_plan".to_string(),
                "execute_plan".to_string(),
            ],
            &[PROJECT_ID],
        )
        .unwrap();

    let help = run_cli(&roaming, token, &["help"]);
    assert_eq!(help["ok"], true, "{help:#}");
    assert_eq!(help["data"]["schema"], "codehangar/cli-help/1");
    let help_commands = help["data"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command.as_str().unwrap().to_string())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    seed_one_child(&credential_path, token);
    let capabilities = run_cli(&roaming, token, &["capabilities"]);
    assert_eq!(capabilities["ok"], true, "{capabilities:#}");
    let cli_commands = &capabilities["data"]["cliCommands"];
    assert_eq!(cli_commands["vocabulary"], "codehangar/cli-help/1");
    for category in ["direct", "queued"] {
        for command in cli_commands[category].as_array().unwrap() {
            let command = command.as_str().unwrap();
            assert!(
                help_commands.contains(command),
                "server advertised an unknown {category} CLI command {command:?}"
            );
        }
    }
    let direct = cli_commands["direct"].as_array().unwrap();
    assert!(direct.iter().any(|command| command == "adapters"));
    assert!(direct.iter().any(|command| command == "orphans check"));
    assert!(direct.iter().any(|command| command == "cleanup inspect"));
    assert!(direct.iter().any(|command| command == "app call"));
    assert_eq!(
        cli_commands["queued"],
        serde_json::json!([
            "cleanup request-review",
            "ask add-folder",
            "ask folder-change",
            "ask backup",
            "ask move-to-recovery",
            "ask delete-files"
        ])
    );
    let cli_command_json = serde_json::to_string(cli_commands).unwrap();
    assert!(!cli_command_json.contains("plan.preview"));
    assert!(!cli_command_json.contains("projects.context"));
    assert!(!cli_command_json.contains("adapters.list"));
    assert!(!cli_command_json.contains("orphans.check"));
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    seed_one_child(&credential_path, token);
    let projects = run_cli(&roaming, token, &["projects"]);
    assert_eq!(projects["ok"], true, "{projects:#}");
    let visible_projects = projects["data"]["projects"].as_array().unwrap();
    assert_eq!(
        visible_projects.len(),
        1,
        "the profile must see only its granted project"
    );
    assert_eq!(visible_projects[0]["id"], PROJECT_ID);
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    // "Never" is an answer, not a broken one.
    seed_one_child(&credential_path, token);
    let reviewed = run_cli(
        &roaming,
        token,
        &[
            "app",
            "call",
            "project_review_checkpoint",
            "--args",
            &serde_json::json!({ "projectId": PROJECT_ID }).to_string(),
        ],
    );
    assert_eq!(reviewed["ok"], true, "{reviewed:#}");
    assert!(reviewed["data"].is_null(), "{reviewed:#}");
    assert!(reviewed["error"].is_null(), "{reviewed:#}");
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    seed_one_child(&credential_path, token);
    let nav = run_cli(
        &roaming,
        token,
        &["nav", "--project-id", &PROJECT_ID.to_string()],
    );
    assert_eq!(nav["ok"], true, "{nav:#}");
    let items = nav["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{nav:#}");
    assert_eq!(items[0]["nodeId"], NODE_ID);
    assert_eq!(items[0]["displayName"], "artifact.md");
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    seed_one_child(&credential_path, token);
    let markdown = run_cli(
        &roaming,
        token,
        &["markdown", "read", "--node-id", &NODE_ID.to_string()],
    );
    assert_eq!(markdown["ok"], true, "{markdown:#}");
    assert_eq!(markdown["data"]["source"], original);
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);
    assert_source_unchanged(&source, original);

    seed_one_child(&credential_path, token);
    let inspection = run_cli(
        &roaming,
        token,
        &[
            "cleanup",
            "inspect",
            "--target-node-id",
            &NODE_ID.to_string(),
            "--operation",
            "move-to-holding",
            "--action-label",
            "Review synthetic fixture",
        ],
    );
    assert_eq!(inspection["ok"], true, "{inspection:#}");
    assert_eq!(inspection["command"], "cleanup inspect");
    assert_eq!(inspection["data"]["queueEligible"], true, "{inspection:#}");
    assert_eq!(inspection["data"]["modelAdviceAuthority"], "advisory_only");
    let inspection_id = inspection["data"]["inspectionId"]
        .as_str()
        .expect("eligible inspection has a capability")
        .to_string();
    assert_eq!(inspection_id.len(), 64);
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);
    assert_source_unchanged(&source, original);
    assert!(agent_requests_pending(&state).unwrap().is_empty());

    seed_one_child(&credential_path, token);
    let queued = run_cli(
        &roaming,
        token,
        &[
            "cleanup",
            "request-review",
            "--inspection-id",
            &inspection_id,
            "--client-request-id",
            "owner-qa:default:00112233445566778899aabb",
        ],
    );
    assert_eq!(queued["ok"], true, "{queued:#}");
    assert_eq!(queued["command"], "cleanup request-review");
    assert_eq!(queued["status"], "awaiting_human");
    assert_eq!(queued["data"]["status"], "awaiting_human");
    assert_eq!(queued["data"]["executed"], false);
    assert_eq!(queued["data"]["replayed"], false);
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);
    let pending = agent_requests_pending(&state).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].status, "pending");
    assert_source_unchanged(&source, original);

    let rejected =
        agent_request_resolve(&state, pending[0].id, false, ResolveInputs::default()).unwrap();
    assert_eq!(rejected.status, "rejected");
    seed_one_child(&credential_path, token);
    let replay = run_cli(
        &roaming,
        token,
        &[
            "cleanup",
            "request-review",
            "--inspection-id",
            &inspection_id,
            "--client-request-id",
            "owner-qa:default:00112233445566778899aabb",
        ],
    );
    assert_eq!(replay["ok"], true, "{replay:#}");
    assert_eq!(replay["status"], "rejected", "{replay:#}");
    assert_eq!(replay["data"]["status"], "rejected", "{replay:#}");
    assert_eq!(replay["data"]["executed"], false);
    assert_eq!(replay["data"]["replayed"], true);
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);
    assert_source_unchanged(&source, original);

    assert!(db.automation_revoke(agent.id).unwrap());
    let request_id = queued["data"]["requestId"].as_str().unwrap();
    let revocation = run_cli(
        &roaming,
        token,
        &[
            "revocation",
            "verify",
            "--request-id",
            request_id,
            "--client-request-id",
            "owner-qa:default:00112233445566778899aabb",
        ],
    );
    assert_eq!(revocation["ok"], true, "{revocation:#}");
    assert_eq!(revocation["command"], "revocation verify");
    assert_eq!(
        revocation["data"],
        serde_json::json!({
            "schema": "codehangar/cli-revocation-attestation/1",
            "revoked": true,
            "requestMatched": true,
            "inspectionConsumed": true,
            "requestRejected": true,
            "executed": false,
            "authorityEpochAdvancedExactlyOnce": true,
            "liveReadGrants": 0,
            "revocationAuditRecorded": true
        })
    );
    assert_eq!(std::fs::metadata(&credential_path).unwrap().len(), 0);

    let missing_credential = run_cli_output(&roaming, &["whoami"]);
    assert_eq!(missing_credential.status.code(), Some(10));
    let missing_credential = assert_machine_failure(&missing_credential, token);
    assert_eq!(
        missing_credential["error"]["code"],
        "authentication_required"
    );
    assert_source_unchanged(&source, original);
}

fn run_cli(roaming: &Path, token: &str, arguments: &[&str]) -> Value {
    let output = run_cli_output(roaming, arguments);
    assert_machine_output(&output, token)
}

fn run_cli_output(roaming: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code-hangar-synthetic-e2e-child"))
        .args(arguments)
        .env(APPDATA_OVERRIDE_ENV, roaming)
        .env(hangar_credentials::vault::FAKE_VAULT_ENV, "1")
        .output()
        .unwrap()
}

fn assert_machine_output(output: &Output, token: &str) -> Value {
    assert!(
        output.status.success(),
        "status={} stdout={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout.last(), Some(&b'\n'));
    assert_eq!(
        output.stdout.iter().filter(|byte| **byte == b'\n').count(),
        1,
        "stdout must contain exactly one JSON document"
    );
    assert!(!output
        .stdout
        .windows(token.len())
        .any(|window| window == token.as_bytes()));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn assert_machine_failure(output: &Output, token: &str) -> Value {
    assert!(!output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout.last(), Some(&b'\n'));
    assert_eq!(
        output.stdout.iter().filter(|byte| **byte == b'\n').count(),
        1
    );
    assert!(!output
        .stdout
        .windows(token.len())
        .any(|window| window == token.as_bytes()));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn seed_one_child(path: &Path, token: &str) {
    assert_eq!(std::fs::metadata(path).unwrap().len(), 0);
    std::fs::write(path, token.as_bytes()).unwrap();
}

fn assert_source_unchanged(source: &Path, expected: &str) {
    assert!(source.exists());
    assert_eq!(std::fs::read_to_string(source).unwrap(), expected);
}

fn wait_until_ready(state: &AppState) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = startup_status(state);
        if status.state == "ready" {
            return;
        }
        assert_ne!(status.state, "failed", "{}", status.message);
        assert!(Instant::now() < deadline, "database startup timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn insert_mutation_fixture_project(db: &Db, project_dir: &Path, source: &Path) {
    let now = "2026-01-01T00:00:00Z";
    let source_path = source.to_string_lossy();
    let project_path = project_dir.to_string_lossy();
    let identity = hangar_fs::inspect_path_identity(source);
    let (source_stamp, _) = hangar_mutation::inspect_local_mutation_file(source)
        .expect("synthetic source must have a local handle proof");
    let source_mtime = source_stamp
        .modified_unix_seconds
        .expect("synthetic source must have a modification-time proof");
    db.with_recovery_writer(|connection| {
        connection.execute(
            "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
             VALUES(?1, 'project', ?2, 'synthetic-cli-e2e', ?3, ?3, 1)",
            params![PROJECT_ID, project_path.as_ref(), now],
        )?;
        connection.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count,
                              size_apparent, size_allocated, mtime, first_seen_at, last_seen_at, present)
             VALUES(?1, 'file', ?2, 'artifact.md', ?3, ?4,
                    1, ?5, ?5, ?6, ?7, ?7, 1)",
            params![
                NODE_ID,
                source_path.as_ref(),
                identity.volume_id.as_deref(),
                identity.inode_key.as_deref(),
                identity.size_apparent.unwrap_or(0) as i64,
                source_mtime.to_string(),
                now
            ],
        )?;
        connection.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_path, display_name,
                                  item_kind, priority, sort_key, fully_scanned)
             VALUES(?1, ?2, ?1, 'artifact.md', 'artifact.md', 'artifact.md',
                    'file', 0, 'artifact.md', 1)",
            params![NODE_ID, PROJECT_ID],
        )?;
        for family in ["markdown", "workflow"] {
            connection.execute(
                "INSERT INTO relationship_index_state(
                   project_id, family, schema_version, state, built_at, error
                 ) VALUES(?1, ?2, 2, 'ready', ?3, NULL)",
                params![PROJECT_ID, family, now],
            )?;
        }
        Ok::<(), DbError>(())
    })
    .unwrap();
}
