//! Shared Windows Credential Manager boundary.
//!
//! The implementation lives in the local-only hangar-credentials crate so
//! both the desktop AI edition and the stdio MCP connector use the same fixed
//! accounts, fake test store, and no-network credential code.

pub use hangar_credentials::vault::*;

/// Unlike assert_eq!, this never formats the credential, even when a slot should be empty.
#[cfg(test)]
#[track_caller]
pub(crate) fn assert_credential_matches<T: PartialEq>(actual: Option<T>, expected: Option<T>) {
    assert!(actual == expected, "credential mismatch (values withheld)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn credential_mismatch_diagnostic_omits_both_values() {
        for expected in [None, Some("synthetic expected value")] {
            let failure = std::panic::catch_unwind(|| {
                assert_credential_matches(Some("synthetic unexpected value"), expected);
            })
            .expect_err("a credential mismatch should fail");
            // Compare with a boolean so a regression cannot print the panic payload here.
            let message = failure
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| failure.downcast_ref::<String>().map(String::as_str));
            assert!(
                message == Some("credential mismatch (values withheld)"),
                "unexpected credential assertion diagnostic"
            );
        }
    }

    #[test]
    fn this_test_process_uses_the_fake_vault_and_is_recognised_as_a_test_program() {
        assert!(uses_fake_vault());
        // Debug-built subprocesses still recognise the standard Cargo test location.
        let exe = std::env::current_exe().unwrap();
        assert!(is_cargo_test_binary(&exe), "{}", exe.display());
    }

    #[test]
    fn test_workers_use_independent_memory_slots_before_any_key_access() {
        const SLOT: &str = "isolated-worker-test-slot";
        assert!(uses_fake_vault());
        fake_vault_put(SLOT, "parent fixture");
        std::thread::spawn(|| {
            assert!(uses_fake_vault());
            let slot = Name::Account(SLOT);
            assert!(read(slot).is_none());
            write(slot, "worker fixture").unwrap();
            assert_credential_matches(fake::read(SLOT).as_deref(), Some("worker fixture"));
            delete(slot).unwrap();
            assert!(fake::read(SLOT).is_none());
        })
        .join()
        .unwrap();
        assert_credential_matches(fake::read(SLOT).as_deref(), Some("parent fixture"));
        fake_vault_reset();
    }

    #[test]
    fn only_cargo_test_programs_are_recognised() {
        for yes in [
            "C:/Work/CodeHangar/target/debug/deps/hangar_api-0123456789abcdef.exe",
            "C:/x/.local/target-fixk/release/deps/code_hangar_desktop-fedcba9876543210.exe",
            "/home/me/target/debug/deps/hangar_agent-00112233aabbccdd",
        ] {
            assert!(is_cargo_test_binary(&PathBuf::from(yes)), "{yes}");
        }
        for no in [
            r"C:\Program Files\Code Hangar\code-hangar-desktop.exe",
            r"C:\Work\CodeHangar\target\release\code-hangar-desktop.exe",
            r"C:\Work\CodeHangar\target\debug\code-hangar-desktop.exe",
            r"C:\Work\CodeHangar\target\debug\examples\jev_openrouter_smoke.exe",
            r"C:\deps\code-hangar-desktop.exe",
            r"C:\deps\code-hangar-0123456789abcdeg.exe",
            r"C:\target\debug\deps\-0123456789abcdef.exe",
        ] {
            assert!(!is_cargo_test_binary(&PathBuf::from(no)), "{no}");
        }
    }

    #[test]
    fn the_fake_vault_reads_writes_and_deletes_both_kinds_of_name() {
        fake_vault_reset();
        write(Name::Account("ai-provider-api-key"), "synthetic-key-0001").unwrap();
        write(
            Name::Import("code-hangar-import/general-ai"),
            "synthetic-key-0002",
        )
        .unwrap();
        assert_credential_matches(
            read(Name::Account("ai-provider-api-key"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-key-0001"),
        );
        delete(Name::Import("code-hangar-import/general-ai")).unwrap();
        delete(Name::Import("code-hangar-import/general-ai")).unwrap();
        assert_credential_matches(read(Name::Import("code-hangar-import/general-ai")), None);
        fake_vault_reset();
        assert_credential_matches(read(Name::Account("ai-provider-api-key")), None);
    }

    /// No source file other than this one may reach the credential store directly, so every
    /// key a test touches goes through the fake vault above. Hand-run smoke programs under
    /// `examples/` are not tests and are left out.
    #[test]
    fn no_other_source_file_touches_the_credential_store() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let this = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("vault.rs");
        let this = this.canonicalize().unwrap();
        let shared = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hangar-credentials/src/vault.rs")
            .canonicalize()
            .unwrap();
        let patterns = [
            concat!("key", "ring::"),
            concat!("delete_", "credential"),
            concat!("set_", "password("),
            concat!("get_", "password("),
            concat!("Cred", "WriteW"),
            concat!("Cred", "ReadW"),
            concat!("Cred", "DeleteW"),
            concat!("cmd", "key"),
        ];
        let mut offenders = Vec::new();
        let mut stack = vec![root.join("crates"), root.join("apps")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if path.is_dir() {
                    if ![
                        "target",
                        "node_modules",
                        ".local",
                        "examples",
                        "dist",
                        "gen",
                    ]
                    .contains(&name.as_str())
                    {
                        stack.push(path);
                    }
                    continue;
                }
                let canonical = path.canonicalize().ok();
                if !name.ends_with(".rs")
                    || canonical.as_ref() == Some(&this)
                    || canonical.as_ref() == Some(&shared)
                {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                for pattern in patterns {
                    if text.contains(pattern) {
                        offenders.push(format!("{} uses {pattern}", path.display()));
                    }
                }
            }
        }
        assert!(offenders.is_empty(), "{offenders:#?}");
    }

    /// 24 Nov: a release-profile `cargo test` replaced a real saved key. The in-memory vault
    /// now comes from a dev-dependency that each test program must link, and an unused
    /// dev-dependency is never linked: every crate root and `tests/*.rs` file of a package
    /// that reaches saved keys must name it, or that test program uses the real vault.
    #[test]
    fn every_test_program_that_can_reach_saved_keys_links_the_fake_vault() {
        const LINK: &str = "extern crate hangar_test_fixtures as _;";
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut packages = Vec::new();
        for group in ["crates", "apps"] {
            for entry in std::fs::read_dir(root.join(group)).unwrap().flatten() {
                packages.push(entry.path());
                // The desktop app keeps its Rust package one level down.
                packages.push(entry.path().join("src-tauri"));
            }
        }
        let mut offenders = Vec::new();
        let mut checked = 0;
        for package in packages {
            let Ok(manifest) = std::fs::read_to_string(package.join("Cargo.toml")) else {
                continue;
            };
            let name = package.display().to_string();
            if name.ends_with("hangar-credentials") || name.ends_with("hangar-test-fixtures") {
                continue;
            }
            let reaches_keys = manifest.contains("hangar-credentials =")
                || manifest.contains("\"dep:hangar-credentials\"")
                || manifest.contains("hangar-ai =")
                || manifest.contains(concat!("hangar-m", "cp ="));
            if !reaches_keys {
                continue;
            }
            if !manifest.contains("features = [\"credential-vault\"]") {
                offenders.push(format!(
                    "{name}: reaches saved keys but has no hangar-test-fixtures credential-vault dev-dependency"
                ));
                continue;
            }
            let mut programs: Vec<PathBuf> = ["src/lib.rs", "src/main.rs"]
                .iter()
                .map(|file| package.join(file))
                .filter(|file| file.is_file())
                .collect();
            if let Ok(tests) = std::fs::read_dir(package.join("tests")) {
                programs.extend(
                    tests
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|file| file.extension().is_some_and(|ext| ext == "rs")),
                );
            }
            for program in programs {
                checked += 1;
                let text = std::fs::read_to_string(&program).unwrap_or_default();
                if !text.contains(LINK) {
                    offenders.push(format!(
                        "{} does not link the fake vault",
                        program.display()
                    ));
                }
            }
        }
        assert!(
            checked >= 6,
            "the scan found too few test programs: {checked}"
        );
        assert!(offenders.is_empty(), "{offenders:#?}");
    }
}
