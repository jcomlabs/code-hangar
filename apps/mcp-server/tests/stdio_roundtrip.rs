#![cfg(windows)]

#[cfg(test)]
extern crate hangar_test_fixtures as _;

// CV-7: only debug builds stop a test before a real Windows question or sign-in window
// (`hangar_core::native_questions_forbidden`), so tests that link hangar-api never build
// with --release.
#[cfg(all(test, not(debug_assertions)))]
compile_error!("Tests that link hangar-api must not be built with --release: a release test build can open real Windows questions. Run them without --release.");

use std::fs;
use std::process::Command;

#[test]
fn installed_binary_refuses_an_arbitrary_plaintext_database_without_touching_it() {
    let temp = tempfile::tempdir().expect("temporary victim directory");
    let db_path = temp.path().join("codehangar.sqlite3");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("create unrelated SQLite file");
        conn.execute_batch(
            "CREATE TABLE unrelated_private_data(value TEXT NOT NULL);
             INSERT INTO unrelated_private_data(value) VALUES('must remain plaintext');",
        )
        .unwrap();
    }
    let before = fs::read(&db_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_code-hangar-mcp"))
        .env("CODEHANGAR_MCP_TOKEN", "bogus-connector-token")
        .env("CODEHANGAR_DB_PATH", &db_path)
        // Even a spoofed inherited APPDATA cannot expand the allowlist: the
        // executable asks Windows for the known folder instead.
        .env("APPDATA", temp.path())
        .output()
        .expect("run packaged MCP entry point");
    assert!(
        !output.status.success(),
        "an arbitrary catalog path must be refused"
    );
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("raw details were not logged"));
    assert!(!stderr.contains(&db_path.to_string_lossy().to_string()));
    assert!(!stderr.contains("bogus-connector-token"));
    assert_eq!(fs::read(&db_path).unwrap(), before);
    assert!(!temp.path().join("codehangar.sqlite3.key.dpapi").exists());
    assert!(!temp.path().join("codehangar.sqlite3.open.lock").exists());
    assert!(!temp
        .path()
        .join("codehangar.sqlite3.plaintext-migrating")
        .exists());
    assert!(!temp
        .path()
        .join("codehangar.sqlite3.encrypted.tmp")
        .exists());
}

/// This test program links the network-free credential crate without its own cfg(test): it must
/// be recognised, so no test here reaches the real Windows Credential Manager.
#[test]
fn key_tests_here_never_reach_windows_credential_manager() {
    use hangar_api::key_requests::key_vault;
    assert!(key_vault::uses_fake_vault());
    let exe = std::env::current_exe().unwrap();
    assert!(key_vault::is_cargo_test_binary(&exe), "{}", exe.display());
}
