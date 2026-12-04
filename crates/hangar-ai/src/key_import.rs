//! Credential handling is shared with the local-only stdio connector.
//!
//! The canonical implementation lives in hangar-credentials so an MCP binary
//! can validate, stage, and save a human-approved key without linking this
//! crate's HTTP client.

pub use hangar_credentials::key_import::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_vault;
    use crate::vault::assert_credential_matches;

    const JEV_KEY: &str = "synthetic-typesafe-key-0001";
    const OPENROUTER_KEY: &str = "synthetic-openrouter-key-0002";
    const GENERAL_KEY: &str = "synthetic-general-key-0003";

    #[test]
    fn agreed_names_are_fixed_distinct_and_documented() {
        let targets: Vec<_> = KeyEntry::ALL.iter().map(|e| e.import_target()).collect();
        assert_eq!(
            targets,
            [
                "code-hangar-import/jev-typesafe",
                "code-hangar-import/jev-openrouter",
                "code-hangar-import/general-ai"
            ]
        );
        for entry in KeyEntry::ALL {
            assert!(entry.import_target().starts_with(IMPORT_PREFIX));
            assert_eq!(KeyEntry::from_tag(entry.tag()).unwrap(), entry);
        }
        let error = KeyEntry::from_tag("jev_compatible").unwrap_err();
        assert!(!error.contains("jev_compatible"), "{error}");
        let doc = include_str!("../../../docs/local-intelligence-and-connector.md");
        for target in targets {
            assert!(doc.contains(target), "{target} is not documented");
        }
    }

    #[test]
    fn found_never_carries_the_key_and_uses_nothing() {
        test_vault::clear();
        assert!(found().is_empty());
        test_vault::put("code-hangar-import/jev-openrouter", OPENROUTER_KEY);
        test_vault::put("code-hangar-import/general-ai", "   ");
        let seen = found();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].entry, "jev_openrouter");
        assert_eq!(seen[0].label, "Jev at OpenRouter");
        let shown = serde_json::to_string(&seen).unwrap();
        assert!(!shown.contains(OPENROUTER_KEY));
        // Finding it saved nothing anywhere.
        assert!(!crate::decision::key_status(
            crate::decision::KeySlot::JevOpenRouter,
            None
        ));
        assert!(!crate::key_status());
        test_vault::clear();
    }

    #[test]
    fn accept_saves_each_key_into_its_own_slot_and_preserves_the_external_copy() {
        test_vault::clear();
        test_vault::put("code-hangar-import/jev-openrouter", OPENROUTER_KEY);
        let said = accept(KeyEntry::JevOpenRouter, false, None).unwrap();
        assert!(!said.contains(OPENROUTER_KEY));
        // Bound to OpenRouter as a key typed in Settings is, and never visible to General AI.
        assert!(crate::decision::key_status(
            crate::decision::KeySlot::JevOpenRouter,
            None
        ));
        assert!(!crate::decision::key_status(
            crate::decision::KeySlot::Jev,
            None
        ));
        assert!(!crate::key_status());
        assert_credential_matches(
            test_vault::read("code-hangar-import/jev-openrouter").as_deref(),
            Some(OPENROUTER_KEY),
        );

        test_vault::put("code-hangar-import/general-ai", GENERAL_KEY);
        // General AI's key needs the online service address it is for, and is bound to it.
        let error = accept(KeyEntry::GeneralAi, false, None).unwrap_err();
        assert!(error.contains("no online service address"));
        assert!(!crate::key_status());
        accept(
            KeyEntry::GeneralAi,
            false,
            Some("https://api.openai.com/v1"),
        )
        .unwrap();
        assert!(crate::key_status());
        assert!(crate::key_status_for("https://api.openai.com/v1/chat"));
        assert!(!crate::key_status_for("https://openrouter.ai/api/v1"));
        assert_credential_matches(
            test_vault::read("code-hangar-import/general-ai").as_deref(),
            Some(GENERAL_KEY),
        );

        test_vault::put("code-hangar-import/jev-typesafe", JEV_KEY);
        accept(KeyEntry::JevTypeSafe, false, None).unwrap();
        assert!(crate::decision::key_status(
            crate::decision::KeySlot::Jev,
            None
        ));
        test_vault::clear();
    }

    #[test]
    fn a_refused_key_stays_waiting_and_nothing_is_saved() {
        test_vault::clear();
        test_vault::put("code-hangar-import/jev-typesafe", "short key");
        let error = accept(KeyEntry::JevTypeSafe, false, None).unwrap_err();
        assert!(!error.contains("short key"));
        assert!(error.contains("Nothing was saved"));
        assert!(!crate::decision::key_status(
            crate::decision::KeySlot::Jev,
            None
        ));
        assert!(test_vault::read("code-hangar-import/jev-typesafe").is_some());
        // Nothing waiting: nothing saved, and the message says so.
        assert!(accept(
            KeyEntry::GeneralAi,
            false,
            Some("https://api.openai.com/v1")
        )
        .unwrap_err()
        .contains("Nothing was saved"));
        // Declining gives manual-removal guidance and preserves the externally
        // owned slot: a source process could replace it concurrently.
        let said = discard(KeyEntry::JevTypeSafe).unwrap();
        assert!(said.contains("manually"));
        assert_credential_matches(
            test_vault::read("code-hangar-import/jev-typesafe").as_deref(),
            Some("short key"),
        );
        assert!(!crate::decision::key_status(
            crate::decision::KeySlot::Jev,
            None
        ));
        test_vault::clear();
    }

    #[test]
    fn a_key_that_would_replace_a_saved_one_says_so_and_needs_its_own_confirmation() {
        test_vault::clear();
        crate::decision::key_set(
            crate::decision::KeySlot::JevOpenRouter,
            OPENROUTER_KEY,
            None,
        )
        .unwrap();
        test_vault::put(
            "code-hangar-import/jev-openrouter",
            "synthetic-openrouter-key-0009",
        );
        test_vault::put("code-hangar-import/jev-typesafe", JEV_KEY);
        let seen = found();
        let openrouter = seen.iter().find(|f| f.entry == "jev_openrouter").unwrap();
        let typesafe = seen.iter().find(|f| f.entry == "jev_typesafe").unwrap();
        assert!(openrouter.replaces_saved_key);
        assert!(!typesafe.replaces_saved_key);
        assert!(serde_json::to_string(&seen)
            .unwrap()
            .contains("\"replacesSavedKey\":true"));

        // Without the confirmation: nothing replaced, the key keeps waiting.
        let error = accept(KeyEntry::JevOpenRouter, false, None).unwrap_err();
        assert!(
            error.contains("This replaces the key already saved for Jev at OpenRouter."),
            "missing credential replacement notice"
        );
        assert!(error.contains("Nothing was saved"));
        assert!(!error.contains("synthetic-openrouter-key-0009"));
        assert!(test_vault::read("code-hangar-import/jev-openrouter").is_some());
        assert!(test_vault::read("jev-openrouter-decision-api-key")
            .unwrap()
            .ends_with(OPENROUTER_KEY));

        // Confirmed: replaced, while the externally owned waiting copy stays
        // available for checked manual removal.
        accept(KeyEntry::JevOpenRouter, true, None).unwrap();
        assert!(test_vault::read("jev-openrouter-decision-api-key")
            .unwrap()
            .ends_with("synthetic-openrouter-key-0009"));
        assert_credential_matches(
            test_vault::read("code-hangar-import/jev-openrouter").as_deref(),
            Some("synthetic-openrouter-key-0009"),
        );
        // An entry with nothing saved needs no extra confirmation.
        accept(KeyEntry::JevTypeSafe, false, None).unwrap();
        test_vault::clear();
    }

    #[test]
    fn wipe_json_terminally_consumes_every_object_entry() {
        let mut request = serde_json::json!({
            "entry": "general_ai",
            "key": "synthetic-general-key-0003",
            "nested": [{ "key": "synthetic-general-key-0004" }],
            "n": 3
        });
        wipe_json(&mut request);
        let text = request.to_string();
        assert!(!text.contains("synthetic"));
        assert!(!text.contains("general_ai"));
        assert!(request == serde_json::json!({}));
    }

    #[test]
    fn check_errors_never_repeat_the_key() {
        for entry in KeyEntry::ALL {
            for bad in ["", "tiny", "has spaces inside it", "tab\tinside-a-long-key"] {
                let error = check(entry, bad).unwrap_err();
                assert!(bad.is_empty() || !error.contains(bad));
                assert!(error.contains(entry.label()));
            }
        }
        assert!(check(KeyEntry::GeneralAi, GENERAL_KEY).is_ok());
    }
}
