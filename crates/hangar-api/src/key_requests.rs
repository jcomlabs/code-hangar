//! Keys found in Windows Credential Manager under an agreed name (`code-hangar-import/*`),
//! offered to the person in Settings › AI assistance. Code Hangar never returns a key.
//!
//! A connected AI app can no longer send Code Hangar a key: the old `request_key_save` path was
//! retired on 31 Oct 2026. An app asks the person to type one instead (`request_key_entry`), and
//! Windows' own key window takes it straight into Code Hangar's key store. A `key_save` request
//! left waiting in an older catalog is closed as no longer supported
//! (`Db::agent_requests_expire`); it never held a key, because keys were only ever in memory.
use hangar_credentials::key_import::{self, KeyEntry};
use serde::Serialize;

use super::{to_message, AppState, Db};

/// For the connected-app server: overwrite a request (and its read buffer) that may carry a
/// session token or other private text.
pub use hangar_credentials::key_import::{wipe_json, Zeroize, Zeroizing as WipedOnDrop};
/// Where keys are saved; its guard (`uses_fake_vault`) lets other crates' tests prove they never
/// reach the real Windows Credential Manager.
pub use hangar_credentials::vault as key_vault;

/// The host of General AI's saved online service address. Parsing and policy
/// validation live in the credential-only crate, so the stdio connector does
/// not link the online AI transport merely to bind a key to its destination.
fn general_online_host(settings: &hangar_core::GeneralAiSettings) -> Option<String> {
    hangar_credentials::validate_remote_endpoint(settings.online.base_url.trim())
        .ok()
        .and_then(|()| hangar_credentials::endpoint_host(&settings.online.base_url))
}

fn general_key_saved_note(host: &str, active: &str) -> String {
    if active == "api" {
        format!("Saved for {host}.")
    } else {
        format!("Saved for {host}, used when you choose Online AI service.")
    }
}

const NOT_SAVED: &str = "Nothing was saved.";

/// Where General AI sends its key: the host of its saved online service address, whichever
/// option is active. Refused
/// when no online service address is saved yet, because the key would be tied to nothing.
fn general_ai_destination(db: &Db) -> Result<String, String> {
    let settings = db.general_ai_settings().map_err(to_message)?;
    general_online_host(&settings).ok_or_else(|| {
        format!("General AI has no online service address yet, so this key can't be saved for it. Open Settings › AI assistance › Set up Explain with AI, choose Online AI service with your API key and save its address first. {NOT_SAVED}")
    })
}

/// General AI's saved online service address, which a General AI key is tied to.
fn general_ai_address(db: &Db) -> Option<String> {
    let settings = db.general_ai_settings().ok()?;
    general_online_host(&settings).map(|_| settings.online.base_url)
}

/// Exact General AI origin a credential is bound to.  The dialog may show the
/// shorter host, but its native binding also carries this scheme/host/port
/// value so changing only the port cannot redirect an approved key.
fn general_ai_origin(db: &Db) -> Option<String> {
    general_ai_address(db).and_then(|address| key_import::endpoint_origin(&address))
}

/// Whether a key for `entry` is used as things are now: always for Jev; for General AI only
/// while its online service is the active option.
fn used_now(db: &Db, entry: KeyEntry) -> bool {
    match entry {
        KeyEntry::GeneralAi => db
            .general_ai_settings()
            .is_ok_and(|settings| settings.active == "api"),
        KeyEntry::JevTypeSafe | KeyEntry::JevOpenRouter => true,
    }
}

/// After a General AI key is saved: "Saved for api.openai.com, used when you choose Online AI
/// service." Nothing for Jev.
fn saved_note(db: &Db, entry: KeyEntry) -> String {
    match (entry, db.general_ai_settings()) {
        (KeyEntry::GeneralAi, Ok(settings)) => general_online_host(&settings)
            .map(|host| format!(" {}", general_key_saved_note(&host, &settings.active)))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The online service a key is for, when the entry's destination can change: General AI's host.
/// `None` for Jev, whose places have fixed addresses.
fn destination_of(db: &Db, entry: KeyEntry) -> Result<Option<String>, String> {
    match entry {
        KeyEntry::GeneralAi => general_ai_destination(db).map(Some),
        KeyEntry::JevTypeSafe | KeyEntry::JevOpenRouter => Ok(None),
    }
}

fn destination_origin_of(db: &Db, entry: KeyEntry) -> Result<Option<String>, String> {
    match entry {
        KeyEntry::GeneralAi => {
            general_ai_destination(db)?;
            general_ai_origin(db).map(Some).ok_or_else(|| {
                format!("General AI's online service address is invalid. {NOT_SAVED}")
            })
        }
        KeyEntry::JevTypeSafe | KeyEntry::JevOpenRouter => Ok(None),
    }
}

/// The person approved a key for `approved` (what they were shown); refuse when General AI's
/// service has changed since.
fn check_destination(
    db: &Db,
    entry: KeyEntry,
    approved: Option<&str>,
    approved_origin: Option<&str>,
) -> Result<(), String> {
    let now = destination_of(db, entry)?;
    let now_origin = destination_origin_of(db, entry)?;
    match now {
        Some(now)
            if approved != Some(now.as_str())
                || approved_origin != now_origin.as_deref() =>
        {
            Err(format!(
            "General AI now uses {now}, not the service you were shown. Look at the request again before saving. {NOT_SAVED}"
        ))
        }
        _ => Ok(()),
    }
}

/// A refusal shown before the person answers: nothing was tried yet, so "Nothing was saved."
/// is left off.
fn before_any_answer(why: String) -> String {
    why.trim_end_matches(NOT_SAVED).trim_end().to_string()
}

/// What the person was shown when they chose "Use this key" for a key found in Windows
/// Credential Manager (never the key).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyApproval {
    /// They were told the key replaces the one already saved for the entry, and agreed.
    pub replace_confirmed: bool,
    /// For General AI: the online service they were shown.
    pub destination: Option<String>,
    /// Exact scheme/host/port of that service. The shorter `destination` is display text only.
    pub destination_origin: Option<String>,
}

/// A key found in Windows Credential Manager under an agreed name, as Code Hangar offers it.
/// Never the key.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyImportOffer {
    #[serde(flatten)]
    pub found: key_import::FoundImport,
    /// For General AI: the host of the online service the key would be sent to.
    pub destination: Option<String>,
    /// The key is used as things are now; false for a General AI key while another option than
    /// the online service is active ("used when you choose Online AI service").
    pub used_now: bool,
    /// Why it can't be used as things are now (no online service address saved yet), if so.
    pub unavailable: Option<String>,
}

/// Exact, non-secret facts bound to removal of a waiting imported credential.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyImportDiscardFacts {
    pub entry: String,
    pub label: String,
    pub target: String,
    pub credential_fingerprint: String,
}

/// Exact, non-secret facts a native dialog authorizes when a staged
/// credential is accepted. The waiting bytes, every destination slot and the
/// General AI origin are bound so a concurrent invoke cannot redirect or
/// replace a different key.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyImportAcceptFacts {
    pub entry: String,
    pub label: String,
    pub target: String,
    pub waiting_fingerprint: String,
    pub saved_fingerprints: Vec<Option<String>>,
    pub replaces_saved_key: bool,
    pub destination: Option<String>,
}

/// Way A (Windows Credential Manager): the entries with a key waiting under their agreed name.
/// Never the key.
pub fn key_import_found(state: &AppState) -> Result<Vec<KeyImportOffer>, String> {
    let db = state.db()?;
    Ok(key_import::found()
        .into_iter()
        .map(|found| {
            let entry = KeyEntry::from_tag(&found.entry);
            let (destination, unavailable) =
                match entry.clone().and_then(|entry| destination_of(&db, entry)) {
                    Ok(destination) => (destination, None),
                    Err(why) => (None, Some(before_any_answer(why))),
                };
            KeyImportOffer {
                used_now: entry.is_ok_and(|entry| used_now(&db, entry)),
                found,
                destination,
                unavailable,
            }
        })
        .collect())
}

pub fn key_import_accept_facts(
    state: &AppState,
    entry: &str,
) -> Result<KeyImportAcceptFacts, String> {
    let entry = KeyEntry::from_tag(entry)?;
    let db = state.db()?;
    let waiting_fingerprint = key_import::import_fingerprint(entry).ok_or_else(|| {
        format!(
            "No key for {} is waiting in Windows Credential Manager any more. Nothing was saved.",
            entry.label()
        )
    })?;
    let saved_fingerprints = key_import::saved_key_fingerprints(entry);
    Ok(KeyImportAcceptFacts {
        entry: entry.tag().into(),
        label: entry.label().into(),
        target: entry.import_target().into(),
        waiting_fingerprint,
        replaces_saved_key: saved_fingerprints.iter().any(Option::is_some),
        saved_fingerprints,
        destination: destination_of(&db, entry)?,
    })
}

pub fn key_import_accept_confirmed(
    state: &AppState,
    facts: &KeyImportAcceptFacts,
) -> Result<String, String> {
    let entry = KeyEntry::from_tag(&facts.entry)?;
    if &key_import_accept_facts(state, &facts.entry)? != facts
        || entry.label() != facts.label
        || entry.import_target() != facts.target
    {
        return Err(
            "The waiting key, destination or saved credential changed during the Windows confirmation. Review it again; nothing was saved."
                .into(),
        );
    }
    let db = state.db()?;
    let result = key_import::accept_exact(
        entry,
        &facts.waiting_fingerprint,
        &facts.saved_fingerprints,
        general_ai_address(&db).as_deref(),
    )
    .map(|said| format!("{said}{}", saved_note(&db, entry)));
    let _ = match &result {
        Ok(_) => db.automation_log(
            None,
            "key_import",
            "allowed",
            &format!(
                "You used the key for {} after confirming it in Windows. The key isn't recorded.",
                entry.label()
            ),
        ),
        Err(error) => db.automation_log(None, "key_import", "denied", error),
    };
    result
}

/// Way A, after the person's click on "Use this key": copy it into the entry's own slot and
/// retain the externally-owned waiting copy. `approval` says what the person was shown (a key it replaces, and
/// General AI's service). Recorded in the connected-app activity log, without the key.
pub fn key_import_accept(
    state: &AppState,
    entry: &str,
    approval: &KeyApproval,
) -> Result<String, String> {
    let entry = KeyEntry::from_tag(entry)?;
    let db = state.db()?;
    let result = check_destination(
        &db,
        entry,
        approval.destination.as_deref(),
        approval.destination_origin.as_deref(),
    )
    .and_then(|()| {
        key_import::accept(
            entry,
            approval.replace_confirmed,
            general_ai_address(&db).as_deref(),
        )
    })
    .map(|said| format!("{said}{}", saved_note(&db, entry)));
    let _ = match &result {
        Ok(_) => db.automation_log(
            None,
            "key_import",
            "allowed",
            &format!(
                "You used the key for {} found in Windows Credential Manager. The key isn't recorded.",
                entry.label()
            ),
        ),
        Err(error) => db.automation_log(None, "key_import", "denied", error),
    };
    result
}

/// Compatibility path for declining a waiting key. The external slot is kept
/// because Credential Manager has no atomic cross-process delete-if-version.
pub fn key_import_discard(state: &AppState, entry: &str) -> Result<String, String> {
    let entry = KeyEntry::from_tag(entry)?;
    let result = key_import::discard(entry);
    if let (Ok(db), Ok(_)) = (state.db(), &result) {
        let _ = db.automation_log(
            None,
            "key_import_retained",
            "allowed",
            &format!(
                "You declined the waiting key for {}; it was left in Windows Credential Manager for manual removal.",
                entry.label()
            ),
        );
    }
    result
}

pub fn key_import_discard_facts(entry: &str) -> Result<KeyImportDiscardFacts, String> {
    let entry = KeyEntry::from_tag(entry)?;
    let credential_fingerprint = key_import::import_fingerprint(entry).ok_or_else(|| {
        format!(
            "No key for {} is waiting in Windows Credential Manager any more. Nothing was removed.",
            entry.label()
        )
    })?;
    Ok(KeyImportDiscardFacts {
        entry: entry.tag().into(),
        label: entry.label().into(),
        target: entry.import_target().into(),
        credential_fingerprint,
    })
}

pub fn key_import_discard_confirmed(
    state: &AppState,
    facts: &KeyImportDiscardFacts,
) -> Result<String, String> {
    let entry = KeyEntry::from_tag(&facts.entry)?;
    if entry.label() != facts.label || entry.import_target() != facts.target {
        return Err("The waiting-key removal facts are invalid. Nothing was removed.".into());
    }
    let result = key_import::discard_exact(entry, &facts.credential_fingerprint);
    if let (Ok(db), Ok(_)) = (state.db(), &result) {
        let _ = db.automation_log(
            None,
            "key_import_retained",
            "allowed",
            &format!(
                "You declined the waiting key for {}; it was left in Windows Credential Manager for manual removal.",
                entry.label()
            ),
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "synthetic-openrouter-key-for-jev-0042";

    /// Everything Code Hangar stored about requests and activity, as text.
    fn stored_text(state: &AppState) -> String {
        let db = state.db().unwrap();
        let mut text = String::new();
        for agent in db.automation_agents().unwrap() {
            for request in db.agent_requests_for_agent(agent.id).unwrap() {
                text.push_str(&serde_json::to_string(&request).unwrap());
            }
        }
        for entry in db.automation_activity(500).unwrap() {
            text.push_str(&serde_json::to_string(&entry).unwrap());
        }
        text
    }

    /// General AI set to an online service at `base_url`.
    fn general_ai_at(state: &AppState, mode: &str, base_url: &str) {
        state
            .db()
            .unwrap()
            .set_ai_provider_config(&hangar_core::AiProviderConfig {
                mode: mode.to_string(),
                base_url: base_url.to_string(),
                model: "synthetic-model".to_string(),
                format: "chat_completions".to_string(),
            })
            .unwrap();
    }

    #[test]
    fn key_tests_in_this_crate_use_the_fake_vault_never_credential_manager() {
        let state = AppState::memory().unwrap();
        // hangar-credentials is linked here without its own cfg(test): the running test program must be
        // recognised, or a key test would reach the real Windows Credential Manager.
        assert!(key_vault::uses_fake_vault());
        let exe = std::env::current_exe().unwrap();
        assert!(key_vault::is_cargo_test_binary(&exe), "{}", exe.display());
        key_vault::fake_vault_reset();
        general_ai_at(&state, "api", "https://api.openai.com/v1");
        key_import::save(
            KeyEntry::GeneralAi,
            "synthetic-general-key-0077",
            Some("https://api.openai.com/v1"),
        )
        .unwrap();
        assert!(key_import::general_key_status_for(
            "https://api.openai.com/v1"
        ));
        key_vault::fake_vault_reset();
        assert!(!key_import::general_key_status_for(
            "https://api.openai.com/v1"
        ));
    }

    #[test]
    fn a_key_found_in_credential_manager_names_what_it_replaces_and_general_ai_service() {
        let state = AppState::memory().unwrap();
        key_vault::fake_vault_reset();
        assert!(key_import_found(&state).unwrap().is_empty());
        key_import::save(KeyEntry::JevTypeSafe, "synthetic-old-key-0003", None).unwrap();
        // What an AI leaves under the agreed names (in the fake vault).
        key_vault::fake_vault_put("code-hangar-import/jev-typesafe", KEY);
        key_vault::fake_vault_put(
            "code-hangar-import/general-ai",
            "synthetic-general-key-0004",
        );
        general_ai_at(&state, "off", "");
        let offers = key_import_found(&state).unwrap();
        let jev = offers
            .iter()
            .find(|o| o.found.entry == "jev_typesafe")
            .unwrap();
        let general = offers
            .iter()
            .find(|o| o.found.entry == "general_ai")
            .unwrap();
        assert!(jev.found.replaces_saved_key);
        assert_eq!(jev.destination, None);
        assert!(!general.found.replaces_saved_key);
        assert!(general
            .unavailable
            .as_deref()
            .unwrap()
            .contains("no online service address yet"));
        let shown = serde_json::to_string(&offers).unwrap();
        assert!(!shown.contains(KEY) && !shown.contains("synthetic-general-key-0004"));
        assert!(shown.contains("\"replacesSavedKey\":true"), "{shown}");

        // No online service address: refused, and the key keeps waiting.
        let error = key_import_accept(&state, "general_ai", &KeyApproval::default()).unwrap_err();
        assert!(error.contains("no online service address yet"), "{error}");
        assert!(error.contains("Settings › AI assistance › Set up Explain with AI"));
        general_ai_at(&state, "api", "https://api.openai.com/v1");
        let general = key_import_found(&state)
            .unwrap()
            .into_iter()
            .find(|o| o.found.entry == "general_ai")
            .unwrap();
        assert_eq!(general.destination.as_deref(), Some("api.openai.com"));
        // Only for the service the person was shown.
        let error = key_import_accept(&state, "general_ai", &KeyApproval::default()).unwrap_err();
        assert!(
            error.contains("General AI now uses api.openai.com"),
            "{error}"
        );
        let shown_then = KeyApproval {
            replace_confirmed: false,
            destination: Some("api.openai.com".into()),
            destination_origin: Some("https://api.openai.com:443".into()),
        };
        let general_saved = key_import_accept(&state, "general_ai", &shown_then).unwrap();
        assert!(general_saved.contains("waiting copy"), "{general_saved}");
        assert!(key_import::general_key_status_for(
            "https://api.openai.com/v1"
        ));

        // Jev at TypeSafe already has a key: replacing it needs its own confirmation.
        let error = key_import_accept(&state, "jev_typesafe", &KeyApproval::default()).unwrap_err();
        assert!(
            error.contains("This replaces the key already saved for Jev at TypeSafe."),
            "{error}"
        );
        let replace = KeyApproval {
            replace_confirmed: true,
            destination: None,
            ..KeyApproval::default()
        };
        let jev_saved = key_import_accept(&state, "jev_typesafe", &replace).unwrap();
        assert!(jev_saved.contains("waiting copy"), "{jev_saved}");
        let still_waiting = key_import_found(&state).unwrap();
        assert_eq!(still_waiting.len(), 2);
        assert!(still_waiting
            .iter()
            .any(|offer| offer.found.entry == "general_ai"));
        assert!(still_waiting
            .iter()
            .any(|offer| offer.found.entry == "jev_typesafe"));
        assert!(!stored_text(&state).contains(KEY));
    }

    /// `request_key_save` was retired (31 Oct 2026). A catalog from an older version may still
    /// hold its rows, waiting, approved or mid-save. Nothing crashes on them: the first look at
    /// the request lists closes them as no longer supported (there is no key to forget: keys
    /// were only ever in memory), the person's lists never show them, and they can't be answered.
    #[test]
    fn an_old_key_save_request_in_a_catalog_is_closed_as_no_longer_supported() {
        let state = AppState::memory().unwrap();
        let db = state.db().unwrap();
        let agent = db
            .automation_register(
                "Claude",
                &super::super::automation_token_hash("token-old-key-save"),
                &["read_structure".to_string()],
                &[],
            )
            .unwrap();
        let mut ids = Vec::new();
        for status in ["pending", "key_approved", "processing"] {
            let id = db
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO agent_request(agent_id, agent_name, kind, detail, target_kind, payload_json, status, created_at)
                         VALUES(?1, 'Claude', 'key_save', 'Jev at TypeSafe', 'key_entry', '{\"entry\":\"jev_typesafe\"}', ?2, '2026-10-30T10:00:00+00:00')",
                        rusqlite::params![agent.id, status],
                    )?;
                    Ok(conn.last_insert_rowid())
                })
                .unwrap();
            ids.push((id, status));
        }

        // The person's lists load without error and never show them.
        let pending = super::super::agent_requests_pending(&state).unwrap();
        assert!(pending.iter().all(|request| request.kind != "key_save"));
        #[cfg(feature = "online_ai")]
        assert!(crate::ai_client_surface::ai_key_entry_queue(&state)
            .unwrap()
            .is_empty());

        for (id, was) in ids {
            let request = db.agent_request_get(id).unwrap().unwrap();
            let expected = if was == "processing" {
                "failed"
            } else {
                "expired"
            };
            assert_eq!(request.status, expected, "{was}");
            assert!(request.resolved_at.is_some(), "{was}");
            let result = request.result_json.unwrap_or_default();
            assert!(result.contains("no longer"), "{result}");
            // It can't be answered any more.
            assert!(super::super::agent_request_pending_confirmation_facts(&state, id).is_err());
        }
        // The app's own history still reads them, closed.
        let own = db.agent_requests_for_agent(agent.id).unwrap();
        assert_eq!(own.len(), 3);
        assert!(own
            .iter()
            .all(|request| request.status == "expired" || request.status == "failed"));
        // Looking again changes nothing and fails nothing.
        assert!(super::super::agent_requests_pending(&state).is_ok());
    }
}
