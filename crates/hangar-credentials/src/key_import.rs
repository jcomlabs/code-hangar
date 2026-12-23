//! Credential-only support for keys supplied by a connected AI app.
//!
//! The stdio connector can queue a save request without linking the online AI
//! transport. Keys are validated and stored in the same fixed Credential
//! Manager slots and formats the desktop AI edition uses.

use serde::Serialize;
pub use zeroize::{Zeroize, Zeroizing};

use crate::vault::{self, Name};

const JEV_KEY_ACCOUNT: &str = "jev-decision-api-key";
const JEV_OPENROUTER_KEY_ACCOUNT: &str = "jev-openrouter-decision-api-key";
const GENERAL_AI_KEY_ACCOUNT: &str = "ai-provider-api-key";
const LEGACY_GENERAL_AI_KEY_ACCOUNT: &str = "anthropic-api-key";
const OPENROUTER_ENDPOINT: &str = "https://openrouter.ai/api/alpha/decisions";

/// Where the agreed Credential Manager import names start.
pub const IMPORT_PREFIX: &str = "code-hangar-import/";

/// One entry a key can be given for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEntry {
    JevTypeSafe,
    JevOpenRouter,
    GeneralAi,
}

impl KeyEntry {
    pub const ALL: [KeyEntry; 3] = [
        KeyEntry::JevTypeSafe,
        KeyEntry::JevOpenRouter,
        KeyEntry::GeneralAi,
    ];

    pub fn tag(self) -> &'static str {
        match self {
            KeyEntry::JevTypeSafe => "jev_typesafe",
            KeyEntry::JevOpenRouter => "jev_openrouter",
            KeyEntry::GeneralAi => "general_ai",
        }
    }

    /// The error deliberately never repeats attacker-controlled input.
    pub fn from_tag(tag: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|entry| entry.tag() == tag)
            .ok_or_else(|| {
                "Code Hangar doesn't know that entry. Use jev_typesafe, jev_openrouter or general_ai. Nothing was saved."
                    .to_string()
            })
    }

    pub fn label(self) -> &'static str {
        match self {
            KeyEntry::JevTypeSafe => "Jev at TypeSafe",
            KeyEntry::JevOpenRouter => "Jev at OpenRouter",
            KeyEntry::GeneralAi => "General AI",
        }
    }

    pub fn import_target(self) -> &'static str {
        match self {
            KeyEntry::JevTypeSafe => "code-hangar-import/jev-typesafe",
            KeyEntry::JevOpenRouter => "code-hangar-import/jev-openrouter",
            KeyEntry::GeneralAi => "code-hangar-import/general-ai",
        }
    }
}

fn plausible_key(key: &str) -> bool {
    let key = key.trim();
    key.len() >= 12
        && key.len() <= 512
        && key.is_ascii()
        && !key.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Every rule the destination slot applies before writing. Errors never contain the key.
pub fn check(entry: KeyEntry, key: &str) -> Result<(), String> {
    if plausible_key(key) {
        Ok(())
    } else {
        Err(format!(
            "That doesn't look like a valid key for {}. Nothing was saved.",
            entry.label()
        ))
    }
}

fn account_read(account: &str) -> Option<vault::Secret> {
    vault::read(Name::Account(account))
}

#[cfg(test)]
fn stored_origin_key_is_present(stored: &str) -> bool {
    stored
        .split_once('\n')
        .is_some_and(|(origin, key)| !origin.is_empty() && !key.is_empty())
}

fn openrouter_origin() -> String {
    endpoint_origin(OPENROUTER_ENDPOINT).expect("the fixed OpenRouter endpoint has an origin")
}

/// Whether the destination slot already has a usable saved key.
pub fn has_saved_key(entry: KeyEntry) -> bool {
    match entry {
        KeyEntry::JevTypeSafe => account_read(JEV_KEY_ACCOUNT).is_some_and(|key| !key.is_empty()),
        KeyEntry::JevOpenRouter => account_read(JEV_OPENROUTER_KEY_ACCOUNT).is_some_and(|stored| {
            stored
                .split_once('\n')
                .is_some_and(|(origin, key)| origin == openrouter_origin() && !key.is_empty())
        }),
        KeyEntry::GeneralAi => [GENERAL_AI_KEY_ACCOUNT, LEGACY_GENERAL_AI_KEY_ACCOUNT]
            .into_iter()
            .filter_map(account_read)
            .any(|key| !key.is_empty()),
    }
}

fn destination_names(entry: KeyEntry) -> Vec<Name<'static>> {
    match entry {
        KeyEntry::JevTypeSafe => vec![Name::Account(JEV_KEY_ACCOUNT)],
        KeyEntry::JevOpenRouter => vec![Name::Account(JEV_OPENROUTER_KEY_ACCOUNT)],
        KeyEntry::GeneralAi => vec![
            Name::Account(GENERAL_AI_KEY_ACCOUNT),
            Name::Account(LEGACY_GENERAL_AI_KEY_ACCOUNT),
        ],
    }
}

/// Non-secret identities for every destination slot that accepting this entry
/// can replace or retire. They are captured together and later used as a CAS
/// precondition for the exact write.
pub fn saved_key_fingerprints(entry: KeyEntry) -> Vec<Option<String>> {
    vault::fingerprints(&destination_names(entry))
}

pub fn replaces_notice(entry: KeyEntry) -> String {
    format!("This replaces the key already saved for {}.", entry.label())
}

/// Overwrite every JSON string that may carry a key before its buffer is dropped.
///
/// Object keys are strings too, but `serde_json::Map` cannot safely mutate them in
/// place without breaking its lookup invariants. Wiping is a terminal operation, so
/// object entries are taken out, each owned key is zeroized, each value is wiped
/// recursively, and the original object is left empty.
pub fn wipe_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe_json),
        serde_json::Value::Object(map) => {
            for (mut key, mut nested) in std::mem::take(map) {
                key.zeroize();
                wipe_json(&mut nested);
            }
        }
        _ => {}
    }
}

/// Save a key into the exact slot and on-disk format used by the desktop AI edition.
pub fn save(entry: KeyEntry, key: &str, general_ai_address: Option<&str>) -> Result<(), String> {
    save_exact(
        entry,
        key,
        &saved_key_fingerprints(entry),
        general_ai_address,
    )
}

/// General AI's saved keys (its list), as stored now.
fn saved_general_keys() -> crate::general_keys::GeneralKeys {
    account_read(GENERAL_AI_KEY_ACCOUNT)
        .map(|stored| crate::general_keys::parse(&stored))
        .unwrap_or_default()
}

/// Whether General AI keeps a key for this exact service origin.
pub fn general_key_status_for(address: &str) -> bool {
    let Some(wanted) = endpoint_origin(address) else {
        return false;
    };
    saved_general_keys()
        .bound
        .iter()
        .any(|(origin, key)| *origin == wanted && !key.is_empty())
}

/// Whether saving General AI's key for `address` replaces a saved key: that service's own,
/// or one an earlier build saved without a service (keys for other services stay).
fn general_key_replaced(address: Option<&str>) -> bool {
    let keys = saved_general_keys();
    keys.unbound.is_some()
        || account_read(LEGACY_GENERAL_AI_KEY_ACCOUNT).is_some_and(|key| !key.is_empty())
        || address.is_some_and(general_key_status_for)
}

/// A key found under an agreed import name. It never carries the secret.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FoundImport {
    pub entry: String,
    pub label: String,
    pub target: String,
    pub replaces_saved_key: bool,
}

pub fn found() -> Vec<FoundImport> {
    KeyEntry::ALL
        .into_iter()
        .filter(|entry| {
            import_read(entry.import_target()).is_some_and(|key| !key.trim().is_empty())
        })
        .map(|entry| FoundImport {
            entry: entry.tag().into(),
            label: entry.label().into(),
            target: entry.import_target().into(),
            replaces_saved_key: has_saved_key(entry),
        })
        .collect()
}

pub fn accept(
    entry: KeyEntry,
    replace_confirmed: bool,
    general_ai_address: Option<&str>,
) -> Result<String, String> {
    let waiting_fingerprint = import_fingerprint(entry).ok_or_else(|| {
        format!(
            "No key for {} is waiting in Windows Credential Manager any more. Nothing was saved.",
            entry.label()
        )
    })?;
    let saved_fingerprints = saved_key_fingerprints(entry);
    let replaces = match entry {
        KeyEntry::GeneralAi => general_key_replaced(general_ai_address),
        _ => saved_fingerprints.iter().any(Option::is_some),
    };
    if replaces && !replace_confirmed {
        return Err(format!(
            "{} Confirm that you want to replace it. Nothing was saved.",
            replaces_notice(entry)
        ));
    }
    accept_exact(
        entry,
        &waiting_fingerprint,
        &saved_fingerprints,
        general_ai_address,
    )
}

fn prepared_secret(
    slots: &[Option<vault::Secret>],
    entry: KeyEntry,
    key: &str,
    general_ai_address: Option<&str>,
) -> Result<Zeroizing<String>, String> {
    check(entry, key)?;
    let key = key.trim();
    Ok(Zeroizing::new(match entry {
        KeyEntry::JevTypeSafe => key.to_string(),
        KeyEntry::JevOpenRouter => format!("{}\n{key}", openrouter_origin()),
        KeyEntry::GeneralAi => {
            let Some(address) = general_ai_address else {
                return Err(
                    "General AI has no online service address yet, so its key can't be saved. Nothing was saved."
                        .to_string(),
                );
            };
            validate_remote_endpoint(address)?;
            let origin =
                endpoint_origin(address).ok_or_else(|| "That address isn't valid.".to_string())?;
            // Added to General AI's list: the keys for other services stay.
            return Ok(crate::general_keys::with_key(
                &crate::general_keys::from_accounts(slots).bound,
                &origin,
                key,
            ));
        }
    }))
}

/// Save into an entry only while every destination slot still has the exact
/// identities approved by the native dialog.
pub fn save_exact(
    entry: KeyEntry,
    key: &str,
    expected_saved_fingerprints: &[Option<String>],
    general_ai_address: Option<&str>,
) -> Result<(), String> {
    let destinations = destination_names(entry);
    if destinations.len() != expected_saved_fingerprints.len() {
        return Err(
            "The credential confirmation no longer matches its destination. Nothing was saved."
                .into(),
        );
    }
    let destination = destinations[0];
    let cleanup = destinations.iter().copied().skip(1).collect::<Vec<_>>();
    match vault::compare_update_and_cleanup(
        &destinations,
        expected_saved_fingerprints,
        destination,
        &cleanup,
        |slots| prepared_secret(slots, entry, key, general_ai_address),
    )? {
        vault::CompareWriteOutcome::Mismatch => Err(format!(
            "The saved key for {} changed after the Windows confirmation. Review it again; nothing was saved.",
            entry.label()
        )),
        vault::CompareWriteOutcome::Written { .. } => Ok(()),
    }
}

/// Accept exactly the waiting credential and destination state reviewed by the
/// native dialog. The compare, write and read-back verification are serialized
/// inside the vault boundary. The externally-owned waiting slot is deliberately
/// retained: Windows Credential Manager has no atomic delete-if-version API, so
/// deleting it after a comparison could erase a newer key written by the source
/// process between our read and delete.
pub fn accept_exact(
    entry: KeyEntry,
    expected_waiting_fingerprint: &str,
    expected_saved_fingerprints: &[Option<String>],
    general_ai_address: Option<&str>,
) -> Result<String, String> {
    let destinations = destination_names(entry);
    if destinations.len() != expected_saved_fingerprints.len() {
        return Err(
            "The credential confirmation no longer matches its destination. Nothing was saved."
                .into(),
        );
    }
    let waiting = Name::Import(entry.import_target());
    let mut checked = Vec::with_capacity(1 + destinations.len());
    checked.push(waiting);
    checked.extend(destinations.iter().copied());
    let mut expected = Vec::with_capacity(1 + expected_saved_fingerprints.len());
    expected.push(Some(expected_waiting_fingerprint.to_string()));
    expected.extend_from_slice(expected_saved_fingerprints);
    let destination = destinations[0];
    let cleanup = destinations.iter().copied().skip(1).collect::<Vec<_>>();
    match vault::compare_update_and_cleanup(
        &checked, &expected, destination, &cleanup,
        |slots| {
            let key = slots[0].as_ref().ok_or("The waiting credential is no longer available. Nothing was saved.")?;
            prepared_secret(&slots[1..], entry, key, general_ai_address)
        },
    )? {
        vault::CompareWriteOutcome::Mismatch => Err(format!(
            "The waiting key or saved key for {} changed during the Windows confirmation. Review it again; nothing was saved.",
            entry.label()
        )),
        vault::CompareWriteOutcome::Written {
            cleanup_complete: true,
        } => Ok(format!(
            "The key for {} was saved and verified for {}. The waiting copy at {} was kept because Windows cannot conditionally delete an externally updated credential; remove that copy manually in Windows Credential Manager after checking the saved key.",
            entry.label(),
            entry.label(),
            entry.import_target()
        )),
        vault::CompareWriteOutcome::Written {
            cleanup_complete: false,
        } => Ok(format!(
            "The key for {} was saved and verified, but Code Hangar couldn't remove every old app-owned copy. The externally-owned waiting copy at {} was also kept deliberately. Review and remove obsolete copies manually in Windows Credential Manager.",
            entry.label(),
            entry.import_target()
        )),
    }
}

pub fn discard(entry: KeyEntry) -> Result<String, String> {
    Ok(format!(
        "The waiting key for {} was not used and remains at {}. Remove it manually in Windows Credential Manager; Code Hangar will not risk deleting a newer key written by the source process.",
        entry.label(),
        entry.import_target()
    ))
}

/// Non-secret identity for the exact waiting credential bytes.
pub fn import_fingerprint(entry: KeyEntry) -> Option<String> {
    vault::fingerprint(Name::Import(entry.import_target()))
}

/// Recheck the waiting credential shown by the UI, then leave it intact. Windows
/// offers no atomic delete-if-fingerprint operation across processes, so an
/// automatic delete could erase a newer replacement from the source process.
pub fn discard_exact(entry: KeyEntry, expected: &str) -> Result<String, String> {
    match vault::fingerprint(Name::Import(entry.import_target())).as_deref() {
        Some(current) if current == expected => Ok(format!(
            "The waiting key for {} was not used and remains at {}. Remove it manually in Windows Credential Manager; Code Hangar will not risk deleting a newer key written by the source process.",
            entry.label(),
            entry.import_target()
        )),
        _ => Err(format!(
            "The waiting key for {} changed during the Windows confirmation. Review it again; nothing was removed.",
            entry.label()
        )),
    }
}

fn import_read(target: &str) -> Option<vault::Secret> {
    vault::read(Name::Import(target))
}

fn is_loopback_url(url_str: &str) -> Result<(), String> {
    let parsed = url::Url::parse(url_str).map_err(|_| "That address isn't valid.".to_string())?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "The address must start with http:// or https://, not \"{other}://\"."
            ))
        }
    }
    let loopback = match parsed.host() {
        Some(url::Host::Domain(domain)) => domain
            .trim_end_matches('.')
            .eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    loopback
        .then_some(())
        .ok_or_else(|| "The address must point to this PC.".to_string())
}

/// Accept HTTPS, or plain HTTP only to loopback. This validates a saved
/// destination; it performs no DNS lookup or connection.
pub fn validate_remote_endpoint(base_url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(base_url).map_err(|_| "That address isn't valid.".to_string())?;
    // A user name, password, query or fragment would be sent with every request while the
    // approval copy shows only the bare host, so "sent only to X" would not be the whole truth.
    // The Jev-compatible address already refuses these; this one refuses them for the same reason.
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "Remove the user name or password from the address. If the service needs a key, save it in the API key box instead."
                .to_string(),
        );
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Remove the part after ? or # from the address.".to_string());
    }
    match parsed.scheme() {
        "https" => parsed
            .host()
            .map(|_| ())
            .ok_or_else(|| "That address isn't valid.".to_string()),
        "http" => is_loopback_url(base_url).map_err(|_| {
            "An online AI service must use https://, because plain http would send your API key unencrypted. (http is allowed only for a gateway on this PC: 127.0.0.1, localhost or ::1.)"
                .to_string()
        }),
        other => Err(format!(
            "The address must start with http:// or https://, not \"{other}://\"."
        )),
    }
}

/// Canonical scheme, host, and effective port used to bind a stored secret.
pub fn endpoint_origin(url_str: &str) -> Option<String> {
    let parsed = url::Url::parse(url_str.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default();
    let scheme = parsed.scheme().to_ascii_lowercase();
    Some(match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// Host label shown to the user, with a non-default explicit port when present.
pub fn endpoint_host(url_str: &str) -> Option<String> {
    let parsed = url::Url::parse(url_str.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    Some(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "synthetic-key-0001";

    #[test]
    fn failed_general_import_preserves_other_origins_and_retry_merges_the_checked_slots() {
        vault::fake_vault_reset();
        let general = KeyEntry::GeneralAi;
        let a = "https://first.example.invalid";
        let b = "https://second.example.invalid";
        let c = "https://third.example.invalid";
        save(general, KEY, Some(a)).unwrap();
        save(general, "second-synthetic-key", Some(b)).unwrap();
        vault::fake_vault_put(general.import_target(), "third-synthetic-key");
        let expected = saved_key_fingerprints(general);
        let waiting = import_fingerprint(general).unwrap();
        // Reads the staging slot, then Windows refuses to read the destination account.
        vault::fake::fail_read_after(1);
        assert!(accept_exact(general, &waiting, &expected, Some(c)).is_err());
        assert_eq!(saved_key_fingerprints(general), expected);
        assert_eq!(
            import_fingerprint(general).as_deref(),
            Some(waiting.as_str())
        );
        assert!(!general_key_status_for(c));

        accept_exact(general, &waiting, &expected, Some(c)).unwrap();
        assert!([a, b, c]
            .iter()
            .all(|address| general_key_status_for(address)));
        assert_eq!(
            import_fingerprint(general).as_deref(),
            Some(waiting.as_str())
        );
    }

    #[test]
    fn each_entry_uses_a_distinct_compatible_slot() {
        vault::fake_vault_reset();
        save(KeyEntry::JevTypeSafe, KEY, None).unwrap();
        save(KeyEntry::JevOpenRouter, KEY, None).unwrap();
        save(KeyEntry::GeneralAi, KEY, Some("https://api.openai.com/v1")).unwrap();
        assert!(has_saved_key(KeyEntry::JevTypeSafe));
        assert!(has_saved_key(KeyEntry::JevOpenRouter));
        assert!(general_key_status_for("https://api.openai.com/v1/chat"));
        assert!(!general_key_status_for("https://openrouter.ai/api/v1"));
        assert_eq!(
            vault::fake::read(JEV_OPENROUTER_KEY_ACCOUNT).as_deref(),
            Some("https://openrouter.ai:443\nsynthetic-key-0001")
        );
        vault::fake_vault_reset();
    }

    #[test]
    fn malformed_keys_and_cleartext_remote_destinations_are_refused_without_echoing_key() {
        vault::fake_vault_reset();
        let secret = "spaces are secret";
        let error = save(KeyEntry::GeneralAi, secret, Some("https://api.example/v1")).unwrap_err();
        assert!(!error.contains(secret));
        let error = save(KeyEntry::GeneralAi, KEY, Some("http://api.example/v1")).unwrap_err();
        assert!(error.contains("Nothing was changed") || error.contains("plain http"));
        assert!(!has_saved_key(KeyEntry::GeneralAi));
    }

    #[test]
    fn import_accept_saves_but_preserves_externally_owned_staging_slot() {
        vault::fake_vault_reset();
        vault::fake_vault_put(KeyEntry::JevTypeSafe.import_target(), KEY);
        assert_eq!(found().len(), 1);
        accept(KeyEntry::JevTypeSafe, false, None).unwrap();
        assert_eq!(found().len(), 1);
        assert!(has_saved_key(KeyEntry::JevTypeSafe));
        vault::fake_vault_reset();
    }

    #[test]
    fn discard_guidance_never_deletes_externally_owned_staging_slot() {
        vault::fake_vault_reset();
        vault::fake_vault_put(KeyEntry::JevTypeSafe.import_target(), KEY);
        let fingerprint = import_fingerprint(KeyEntry::JevTypeSafe).unwrap();
        let message = discard_exact(KeyEntry::JevTypeSafe, &fingerprint).unwrap();
        assert!(message.contains("manually"));
        assert_eq!(found().len(), 1);
        vault::fake_vault_reset();
    }

    #[test]
    fn backslash_and_non_loopback_http_destinations_are_rejected() {
        for address in [
            "http://evil.example\\@localhost/v1",
            "http://192.168.1.20/v1",
            "ftp://api.example/v1",
        ] {
            assert!(validate_remote_endpoint(address).is_err(), "{address}");
        }
        // A user name, password, query or fragment would be sent with every request while the
        // approval copy shows only the bare host. Assembled here rather than written out, so this
        // file never carries a credentialed URI for the secret scanner to find.
        for address in [
            format!("https://{}:{}@api.example/v1", "user", "secret"),
            format!("https://{}@api.example/v1", "user"),
            format!("https://api.example/v1?{}={}", "token", "secret"),
            format!("https://api.example/v1#{}", "fragment"),
        ] {
            assert!(validate_remote_endpoint(&address).is_err(), "{address}");
        }
        assert!(validate_remote_endpoint("http://127.0.0.1:4000/v1").is_ok());
        assert!(validate_remote_endpoint("https://api.example/v1").is_ok());
    }

    #[test]
    fn json_wipe_overwrites_nested_strings_and_object_keys() {
        let synthetic_key = "synthetic-object-key-0002";
        let mut object = serde_json::Map::new();
        object.insert(
            synthetic_key.to_string(),
            serde_json::json!([KEY, {"nested": KEY}]),
        );
        let mut value = serde_json::Value::Array(vec![
            serde_json::Value::String(KEY.to_string()),
            serde_json::Value::Object(object),
            serde_json::json!(3),
        ]);

        wipe_json(&mut value);

        assert!(!value.to_string().contains(KEY));
        assert!(!value.to_string().contains(synthetic_key));
        assert_eq!(value[0], "");
        assert!(value[1].as_object().is_some_and(|map| map.is_empty()));
        assert_eq!(value[2], 3);
    }

    #[test]
    fn stored_origin_shape_requires_both_parts() {
        assert!(stored_origin_key_is_present("https://api.example:443\nkey"));
        assert!(!stored_origin_key_is_present("\nkey"));
        assert!(!stored_origin_key_is_present("origin\n"));
    }
}
