use crate::{to_message, AppState};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const MAX_PRESETS: usize = 12;
const MAX_JSON_BYTES: usize = 64 * 1024;
const MAX_NAME_CHARS: usize = 120;
const MAX_KEYWORD_CHARS: usize = 512;
const MAX_CUSTOM_MIB: u64 = 16_777_216;
const MAX_FOLDER_PLACES: usize = 32;
const MAX_FOLDER_CHARS: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LostProjectPreset {
    name: String,
    stale_preset: String,
    signals: Vec<String>,
    keyword: String,
    min_preset: String,
    #[serde(rename = "customMiB")]
    custom_mib: u64,
    include_partial: bool,
}

fn allowed_stale_preset(value: &str) -> bool {
    matches!(
        value,
        "any" | "forgotten" | "unfinished" | "untracked" | "suspicious" | "custom"
    )
}

fn allowed_min_preset(value: &str) -> bool {
    matches!(value, "0" | "100m" | "1g" | "custom")
}

fn allowed_signal(value: &str) -> bool {
    matches!(
        value,
        "no_recent_opens"
            | "no_context"
            | "git_absent"
            | "name_markers"
            | "partial_inventory"
            | "keyword_match"
    )
}

fn normalize_lost_project_presets(raw: &str) -> Result<String, String> {
    if raw.len() > MAX_JSON_BYTES {
        return Err("Saved filters are too large. Nothing was stored.".to_string());
    }
    let mut presets: Vec<LostProjectPreset> = serde_json::from_str(raw).map_err(|_| {
        "Saved filters are not in the expected format. Nothing was stored.".to_string()
    })?;
    if presets.len() > MAX_PRESETS {
        return Err("Only 12 saved filters can be kept. Nothing was stored.".to_string());
    }

    let mut names = HashSet::with_capacity(presets.len());
    for preset in &mut presets {
        preset.name = preset.name.trim().to_string();
        if preset.name.is_empty() || preset.name.chars().count() > MAX_NAME_CHARS {
            return Err(
                "A saved-filter name is empty or too long. Nothing was stored.".to_string(),
            );
        }
        if preset.keyword.chars().count() > MAX_KEYWORD_CHARS {
            return Err("A saved-filter word is too long. Nothing was stored.".to_string());
        }
        if !allowed_stale_preset(&preset.stale_preset)
            || !allowed_min_preset(&preset.min_preset)
            || preset.custom_mib > MAX_CUSTOM_MIB
        {
            return Err(
                "A saved filter contains an unsupported choice. Nothing was stored.".to_string(),
            );
        }
        let mut unique_signals = HashSet::with_capacity(preset.signals.len());
        if preset
            .signals
            .iter()
            .any(|signal| !allowed_signal(signal) || !unique_signals.insert(signal.as_str()))
        {
            return Err(
                "A saved filter contains an unsupported reason. Nothing was stored.".to_string(),
            );
        }
        if !names.insert(preset.name.clone()) {
            return Err("Saved-filter names must be unique. Nothing was stored.".to_string());
        }
    }

    serde_json::to_string(&presets).map_err(|_| {
        "Code Hangar couldn't prepare the saved filters. Nothing was stored.".to_string()
    })
}

/// Store forgotten-project filters in the SQLCipher catalog. The WebView sends
/// a bounded JSON value because the fields are UI-only preferences; it never
/// supplies a setting key or a filesystem path.
pub fn save_lost_project_presets(state: &AppState, presets_json: String) -> Result<(), String> {
    let normalized = normalize_lost_project_presets(&presets_json)?;
    state
        .db()?
        .set_lost_project_presets_json(&normalized)
        .map_err(to_message)
}

/// Return a freshly validated record from the encrypted catalog. Corruption or
/// a newer unsupported shape fails closed instead of feeding arbitrary stored
/// data into the renderer.
pub fn read_lost_project_presets(state: &AppState) -> Result<String, String> {
    let raw = state
        .db()?
        .lost_project_presets_json()
        .map_err(to_message)?
        .unwrap_or_else(|| "[]".to_string());
    normalize_lost_project_presets(&raw)
}

/// Whether `raw` is a small set of "place in the window: folder" pairs, all plain text.
fn are_remembered_folders(raw: &str) -> bool {
    let plain = |text: &str, most: usize| {
        !text.is_empty() && text.chars().count() <= most && !text.chars().any(char::is_control)
    };
    raw.len() <= MAX_JSON_BYTES
        && serde_json::from_str::<BTreeMap<String, String>>(raw).is_ok_and(|folders| {
            folders.len() <= MAX_FOLDER_PLACES
                && folders.iter().all(|(place, folder)| {
                    plain(place, MAX_NAME_CHARS) && plain(folder, MAX_FOLDER_CHARS)
                })
        })
}

/// Keep the folders last used in the folder pickers and in Explorer. A folder's name can say
/// who a client is, so they stay in the encrypted list. They only choose where a picker
/// opens: nothing is read or changed because of them.
pub fn save_remembered_folders(state: &AppState, folders_json: String) -> Result<(), String> {
    if !are_remembered_folders(&folders_json) {
        return Err(
            "The remembered folders are not in the expected format. Nothing was stored."
                .to_string(),
        );
    }
    state
        .db()?
        .set_remembered_folders_json(&folders_json)
        .map_err(to_message)
}

/// The remembered folders. Anything that no longer has the expected shape reads as none.
pub fn read_remembered_folders(state: &AppState) -> Result<String, String> {
    Ok(state
        .db()?
        .remembered_folders_json()
        .map_err(to_message)?
        .filter(|raw| are_remembered_folders(raw))
        .unwrap_or_else(|| "{}".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"[{"name":"  Client archive  ","stalePreset":"custom","signals":["no_context","keyword_match"],"keyword":"Client Z","minPreset":"100m","customMiB":100,"includePartial":false}]"#;

    #[test]
    fn validates_bounds_and_normalizes_names() {
        let normalized = normalize_lost_project_presets(VALID).unwrap();
        let parsed: Vec<LostProjectPreset> = serde_json::from_str(&normalized).unwrap();
        assert_eq!(parsed[0].name, "Client archive");
        assert_eq!(parsed[0].keyword, "Client Z");

        let unknown = VALID.replace("keyword_match", "raw_private_path");
        assert!(normalize_lost_project_presets(&unknown).is_err());
        let duplicate = format!("[{0},{0}]", &VALID[1..VALID.len() - 1]);
        assert!(normalize_lost_project_presets(&duplicate).is_err());
        let oversized = format!("[\"{}\"]", "x".repeat(MAX_JSON_BYTES));
        assert!(normalize_lost_project_presets(&oversized).is_err());
    }

    #[test]
    fn remembered_folders_are_small_plain_and_kept_in_the_encrypted_list() {
        let state = AppState::memory().unwrap();
        assert_eq!(read_remembered_folders(&state).unwrap(), "{}");
        let folders = r#"{"explorer":"D:\\Work\\Client Z","Add a project":"D:\\Work"}"#;
        save_remembered_folders(&state, folders.to_string()).unwrap();
        assert_eq!(read_remembered_folders(&state).unwrap(), folders);

        let many = (0..=MAX_FOLDER_PLACES)
            .map(|place| format!("\"{place}\":\"x\""))
            .collect::<Vec<_>>()
            .join(",");
        for refused in [
            "[]".to_string(),
            r#"{"explorer":1}"#.to_string(),
            r#"{"explorer":""}"#.to_string(),
            r#"{"explorer":"a\nb"}"#.to_string(),
            format!("{{{many}}}"),
            format!(r#"{{"explorer":"{}"}}"#, "x".repeat(MAX_FOLDER_CHARS + 1)),
        ] {
            assert!(
                save_remembered_folders(&state, refused.clone()).is_err(),
                "{refused}"
            );
        }
        assert_eq!(read_remembered_folders(&state).unwrap(), folders);
    }

    #[test]
    fn encrypted_catalog_setting_round_trips_through_public_api() {
        let state = AppState::memory().unwrap();
        save_lost_project_presets(&state, VALID.to_string()).unwrap();
        let stored = read_lost_project_presets(&state).unwrap();
        assert!(stored.contains("Client archive"));
        assert!(!stored.contains("  Client archive  "));
    }
}
