//! "Explain this code" send-gate + orchestration (connector edition only).
//!
//! The stateful API resolves a webview-supplied node id through the inventory before this
//! module receives a path. This module then (a) refuses sensitive paths and files that
//! contain secrets BEFORE anything leaves the machine, (b) assembles the prompt, and (c)
//! hands the gated text to `hangar-ai` for the single outbound call. The API key lives only
//! in the OS keychain (resolved inside `hangar-ai`) and never crosses to JS. Compiled only
//! under `agent_automation`; absent from the strict core lane and Local edition.

use std::fs;
use std::io::Read;
use std::path::Path;

use hangar_core::{AiSendDisclosure, AiWalkthroughPreview, AiWalkthroughSection, SessionChangeSet};
use serde::Serialize;
use std::collections::HashSet;

const READ_CAP: u64 = 60 * 1024;
/// Extra bytes scanned beyond the send cap so a secret straddling the READ_CAP boundary is still
/// caught (only the first READ_CAP bytes are ever sent to a provider).
const SCAN_OVERLAP: u64 = 4 * 1024;
pub(crate) const MAX_TOKENS: u32 = 1200;
const FOLLOW_UP_MAX_TOKENS: u32 = 900;
const WALKTHROUGH_FILE_CAP: u64 = 2 * 1024 * 1024;
const WALKTHROUGH_SECTION_MAX_CHARS: usize = 12 * 1024;
const WALKTHROUGH_TARGET_SECTIONS: usize = 256;
const FOLLOW_UP_QUESTION_MAX_CHARS: usize = 600;
// A selected passage can still be substantial, so allow a bounded same-size response. Whole-file
// rewrite is intentionally not part of the retrospective product.
const REWRITE_MIN_TOKENS: u32 = 256;
const REWRITE_MAX_TOKENS: u32 = 4096;

/// Metadata for the content envelope constructed in the backend for one remote send. For HTTP,
/// the body is the exact wire body. Codex OAuth has a separate protocol handshake. Never retain
/// the body itself in a Windows dialog or a log.
#[derive(Debug, PartialEq, Eq)]
struct RemoteContentSend {
    destination: String,
    transport: String,
    body_bytes: usize,
    body_blake3: String,
    fallback_body: Option<(usize, String)>,
    codex_executable: Option<hangar_ai::codex_oauth::CodexExecutableFacts>,
    source: RemoteContentSource,
    source_blake3: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct RemoteContentSource {
    label: String,
    paths: Vec<String>,
}

impl RemoteContentSource {
    fn path(label: &str, path: &str) -> Self {
        Self {
            label: label.to_string(),
            paths: vec![hangar_core::display_path_for_path(path)],
        }
    }

    fn label(label: &str) -> Self {
        Self {
            label: label.to_string(),
            paths: Vec::new(),
        }
    }

    fn change_set(change_set: &SessionChangeSet) -> Self {
        let mut paths = vec![hangar_core::display_path_for_path(&change_set.path)];
        paths.extend(
            change_set
                .files
                .iter()
                .map(|file| hangar_core::display_path_for_path(&file.path)),
        );
        paths.sort();
        paths.dedup();
        paths.truncate(64);
        Self {
            label: "backend-reconstructed local session changes".to_string(),
            paths,
        }
    }
}

struct PreparedRemoteContentSend {
    summary: RemoteContentSend,
    // When Codex is the transport, this exact signed image remains locked
    // against write/rename/delete across the native Yes and CreateProcess.
    _codex_pin: Option<hangar_ai::codex_oauth::PinnedCodexExecutable>,
}

/// Build the exact send facts. Ordinary use of an already-saved loopback provider remains quiet;
/// a draft reachability test sets `include_loopback` so a compromised webview cannot turn the
/// test command into a silent localhost POST/port scanner.
fn content_send(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
    include_loopback: bool,
) -> Result<Option<PreparedRemoteContentSend>, String> {
    if config.format != hangar_ai::ProviderFormat::CodexOauth {
        let url = hangar_ai::request_url(config)?;
        let is_loopback = hangar_ai::validate_local_endpoint(&url).is_ok();
        if is_loopback {
            if !include_loopback {
                return Ok(None);
            }
        } else if config.local {
            return Err("Not sent: this local AI provider no longer points to this PC.".into());
        } else {
            hangar_ai::validate_remote_endpoint(&url)?;
        }
    }

    let codex_pin = if config.format == hangar_ai::ProviderFormat::CodexOauth {
        Some(hangar_ai::codex_oauth::pin_executable(&config.base_url)?)
    } else {
        None
    };
    let codex_executable = codex_pin.as_ref().map(|pin| pin.facts().clone());

    // Remote explain_stream uses the same complete-response body as explain. Codex OAuth uses
    // this disclosure as a content envelope; its transport also includes a protocol handshake.
    let disclosure = hangar_ai::complete_request_disclosure(config, system, user, max_tokens)?;
    let fallback_body = disclosure.fallback_request_body.as_deref().map(|body| {
        (
            body.len(),
            blake3::hash(body.as_bytes()).to_hex().to_string(),
        )
    });
    let source_json = serde_json::to_vec(source).map_err(|_| {
        "Code Hangar could not bind the AI source facts. Nothing was sent.".to_string()
    })?;
    Ok(Some(PreparedRemoteContentSend {
        summary: RemoteContentSend {
            destination: disclosure.url,
            transport: disclosure.transport,
            body_bytes: disclosure.request_body.len(),
            body_blake3: blake3::hash(disclosure.request_body.as_bytes())
                .to_hex()
                .to_string(),
            fallback_body,
            codex_executable,
            source: source.clone(),
            source_blake3: blake3::hash(&source_json).to_hex().to_string(),
        },
        _codex_pin: codex_pin,
    }))
}

fn remote_content_send(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
) -> Result<Option<PreparedRemoteContentSend>, String> {
    content_send(config, system, user, max_tokens, source, false)
}

/// Test seam: the confirmation and send are independently injected, so refusal can be verified
/// without a real Windows dialog or a network request.
fn with_content_confirmation<T, C, S>(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
    confirm: C,
    send: S,
) -> Result<T, String>
where
    C: FnOnce(&RemoteContentSend) -> Result<bool, String>,
    S: FnOnce() -> Result<T, String>,
{
    match remote_content_send(config, system, user, max_tokens, source)? {
        Some(prepared) => {
            if !confirm(&prepared.summary)? {
                return Err(
                    "Not sent: the Windows confirmation was declined. Nothing left your machine."
                        .into(),
                );
            }
            let result = send();
            drop(prepared);
            result
        }
        None => send(),
    }
}

fn with_content_confirmation_including_loopback<T, C, S>(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
    confirm: C,
    send: S,
) -> Result<T, String>
where
    C: FnOnce(&RemoteContentSend) -> Result<bool, String>,
    S: FnOnce() -> Result<T, String>,
{
    let prepared =
        content_send(config, system, user, max_tokens, source, true)?.ok_or_else(|| {
            "Code Hangar could not bind the exact AI test request. Nothing was sent.".to_string()
        })?;
    if !confirm(&prepared.summary)? {
        return Err(
            "Not sent: the Windows confirmation was declined. Nothing left your machine.".into(),
        );
    }
    let result = send();
    drop(prepared);
    result
}

fn after_native_content_confirmation<T, S>(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
    send: S,
) -> Result<T, String>
where
    S: FnOnce() -> Result<T, String>,
{
    with_content_confirmation(
        config,
        system,
        user,
        max_tokens,
        source,
        confirm_remote_content_send,
        send,
    )
}

fn after_native_content_confirmation_including_loopback<T, S>(
    config: &hangar_ai::ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    source: &RemoteContentSource,
    send: S,
) -> Result<T, String>
where
    S: FnOnce() -> Result<T, String>,
{
    with_content_confirmation_including_loopback(
        config,
        system,
        user,
        max_tokens,
        source,
        confirm_remote_content_send,
        send,
    )
}

#[cfg(windows)]
fn confirm_remote_content_send(summary: &RemoteContentSend) -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing was sent.".to_string()
    })?;

    let base = remote_content_send_message(summary);
    // A question an AI app caused: a quick Yes is asked again (`guarded_yes`).
    hangar_core::guarded_yes(|asked_again| {
        let text = if asked_again {
            format!("{base}\n\n{}", hangar_core::QUICK_YES_AGAIN)
        } else {
            base.clone()
        };
        crate::native_question::ask_yes_no("Code Hangar: send text to an AI?", &text)?.ok_or_else(
            || "Windows couldn't show the AI send confirmation. Nothing was sent.".to_string(),
        )
    })
}

/// What the person reads before text goes to an AI: what is sent, from which files, where it
/// goes and whether that is over the internet. The hashes stay bound in `RemoteContentSend`.
#[cfg(windows)]
fn remote_content_send_message(summary: &RemoteContentSend) -> String {
    use std::fmt::Write;

    // The backend's source labels, in plain words.
    let what = match summary.source.label.as_str() {
        "inventoried local file" => "This file".to_string(),
        "walkthrough of inventoried local file" => "A walkthrough of this file".to_string(),
        "walkthrough follow-up for inventoried local file" => {
            "A follow-up question about this file".to_string()
        }
        "selection from inventoried local file" if hangar_core::ai_caused_questions() => {
            "Text an AI app chose from this file".to_string()
        }
        "selection from inventoried local file" => "Text you selected in this file".to_string(),
        "selected passage from inventoried local file" if hangar_core::ai_caused_questions() => {
            "A passage an AI app chose from this file".to_string()
        }
        "selected passage from inventoried local file" => {
            "A passage you selected in this file".to_string()
        }
        "selected local text" => "Text you selected".to_string(),
        "backend-assembled, secret-gated project context" => {
            "Details about this project, with secrets left out".to_string()
        }
        "backend-reconstructed local session changes" => {
            "The changes your AI conversations recorded".to_string()
        }
        "fixed provider reachability test; no project content"
        | "fixed provider reachability test" => {
            "A short test message, with no project text".to_string()
        }
        other => dialog_safe_text(other),
    };
    let mut message = format!("Send this to an AI?\n\nWhat: {what}");
    if !summary.source.paths.is_empty() {
        message.push_str("\nFrom:");
        for path in summary.source.paths.iter().take(10) {
            let _ = write!(message, "\n- {}", dialog_safe_text(path));
        }
        if summary.source.paths.len() > 10 {
            let _ = write!(message, "\n- and {} more", summary.source.paths.len() - 10);
        }
    }
    let _ = write!(
        message,
        "\nSize: {}\n\nSent to: {}",
        crate::format_bytes_for_message(summary.body_bytes as u64),
        dialog_safe_text(&summary.destination),
    );
    if let Some(codex) = &summary.codex_executable {
        let _ = write!(
            message,
            "\nCodex, installed on this PC, sends it to OpenAI over the internet using your ChatGPT sign-in.\nProgram Windows will run: {}\nPublisher: {}",
            dialog_safe_text(&codex.canonical_path),
            dialog_safe_text(&codex.publisher),
        );
    } else if hangar_ai::validate_local_endpoint(&summary.destination).is_ok() {
        message.push_str("\nThis address is on this PC, so the text stays on this PC.");
    } else {
        message.push_str("\nIt goes over the internet.");
    }
    if let Some((bytes, _)) = &summary.fallback_body {
        let _ = write!(
            message,
            "\nIf the AI can't send its answer bit by bit, Code Hangar sends the same text once more ({}).",
            crate::format_bytes_for_message(*bytes as u64),
        );
    }
    // When an AI app caused this question, the person didn't ask for it: say so.
    if hangar_core::ai_caused_questions() {
        let _ = write!(
            message,
            "\n\n{} asked for this, and the AI's answer goes to that app. Choose Yes only if you want it sent. No sends nothing.",
            crate::safe_export::ai_asker_label()
        );
    } else {
        message.push_str(
            "\n\nChoose Yes only if you just asked for this in Code Hangar. No sends nothing.",
        );
    }
    message
}

#[cfg(not(windows))]
fn confirm_remote_content_send(_summary: &RemoteContentSend) -> Result<bool, String> {
    Err("Remote AI sends require native Windows confirmation. Nothing was sent.".into())
}

#[cfg(windows)]
fn dialog_safe_text(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
            {
                format!("\\u{{{:04x}}}", ch as u32)
            } else {
                ch.to_string()
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(crate) struct AiSelectionRewrite {
    pub source: String,
    /// The selection as the file holds it (with its own line endings).
    pub original: String,
    /// The replacement, with the file's line endings.
    pub replacement: String,
    pub language: String,
}

/// Where `source` reads as `snippet` when each line break of the snippet may be
/// `\r\n` in the file (FN-6): a selection from a text box or the page always
/// has `\n`. Each match as a byte span.
pub(crate) fn line_break_tolerant_matches(source: &str, snippet: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if snippet.is_empty() {
        return found;
    }
    let source_bytes = source.as_bytes();
    let wanted = snippet.as_bytes();
    let mut start = 0;
    while start < source_bytes.len() {
        let (mut s, mut w) = (start, 0);
        while w < wanted.len() && s < source_bytes.len() {
            if source_bytes[s] == wanted[w] {
                s += 1;
                w += 1;
            } else if wanted[w] == b'\n'
                && source_bytes[s] == b'\r'
                && source_bytes.get(s + 1) == Some(&b'\n')
            {
                s += 2;
                w += 1;
            } else {
                break;
            }
        }
        if w == wanted.len() && source.is_char_boundary(start) && source.is_char_boundary(s) {
            found.push((start, s));
            start = s;
        } else {
            start += 1;
        }
    }
    found
}

/// `replacement` with the line endings of `original` (the selection as the file
/// holds it): its k-th line break takes the selection's k-th, and any further
/// break the selection's last, or, for a one-line selection, `default` (FN-6).
pub(crate) fn replacement_with_file_endings(
    original: &str,
    replacement: &str,
    default: &str,
) -> String {
    let endings: Vec<&str> = original
        .match_indices('\n')
        .map(|(at, _)| {
            if original[..at].ends_with('\r') {
                "\r\n"
            } else {
                "\n"
            }
        })
        .collect();
    let plain = replacement.replace("\r\n", "\n");
    let mut out = String::with_capacity(plain.len() + plain.len() / 16);
    for (index, piece) in plain.split('\n').enumerate() {
        if index > 0 {
            out.push_str(
                endings
                    .get(index - 1)
                    .or(endings.last())
                    .copied()
                    .unwrap_or(default),
            );
        }
        out.push_str(piece);
    }
    out
}

/// Read-only preview of an "explain" send: what (if anything) blocks it, and the size/cost.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiExplainPreview {
    /// Non-empty when the file must NOT be sent (sensitive path or secret content). Each
    /// entry is a human reason. When empty, the send is allowed.
    pub blocked: Vec<String>,
    /// Characters that would be sent.
    pub send_chars: usize,
    /// Rough token estimate (chars / 4) for a cost hint — no network call.
    pub est_tokens: u64,
    /// Detected language label from the extension.
    pub language: String,
}

/// A sensitive file by name/path that must never be sent, regardless of content.
fn sensitive_path_reason(path: &Path) -> Option<String> {
    let lower = path.to_string_lossy().to_lowercase();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let sensitive_names = [
        ".env",
        "id_rsa",
        "id_ed25519",
        "id_dsa",
        ".npmrc",
        ".pypirc",
        "credentials",
        ".netrc",
        ".pgpass",
    ];
    if sensitive_names
        .iter()
        .any(|s| name == *s || name.starts_with(&format!("{s}.")))
    {
        return Some(format!("'{name}' is a sensitive file and is never sent."));
    }
    let sensitive_exts = [
        ".pem",
        ".key",
        ".pfx",
        ".p12",
        ".keystore",
        ".der",
        ".asc",
        ".ppk",
    ];
    if sensitive_exts.iter().any(|e| name.ends_with(e)) {
        return Some(format!(
            "'{name}' looks like a key/credential file and is never sent."
        ));
    }
    // Every folder whose files are all sign-in keys (the one rule in hangar-protect).
    if hangar_protect::is_in_private_credential_folder(&lower) {
        return Some(
            "This file is inside a folder of sign-in keys (.ssh, .aws, .gnupg, .kube, or .azure in your user folder) and is never sent."
                .to_string(),
        );
    }
    // Defer to the app-wide sensitivity classification — the SAME built-in rules that gate
    // every on-machine read/preview/FTS path (filenames containing token/secret/credential,
    // `.git/`, etc.). This guarantees the off-machine send boundary is never weaker than the
    // on-machine one, closing gaps the bespoke list above misses (e.g. `api-tokens.md`,
    // `.git/config`). The stateful API enforces the inventory's built-in-derived
    // `protected_level`/`is_sensitive` flags before calling this path/content gate; the
    // user-editable `protected_zone` globs are not yet reflected in those inventory flags
    // (they need a DB connection this helper does not carry), so this gate is their backstop.
    let path_str = path.to_string_lossy();
    if hangar_protect::is_sensitive_path(&path_str)
        || hangar_protect::protected_level_for_path(&path_str).is_some()
    {
        return Some(format!(
            "'{name}' is classified sensitive or Protected by Code Hangar and is never sent."
        ));
    }
    None
}

/// True for a run of `len` chars of secret-ish alphabet starting at `start`.
fn token_run_len(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
            i += 1;
        } else {
            break;
        }
    }
    i - start
}

fn contains_prefixed_token(content: &str, prefix: &str, min_run: usize) -> bool {
    let bytes = content.as_bytes();
    let mut from = 0;
    while let Some(rel) = content[from..].find(prefix) {
        let at = from + rel;
        let run = token_run_len(bytes, at + prefix.len());
        if run >= min_run {
            return true;
        }
        from = at + prefix.len();
    }
    false
}

/// An OpenAI-style `sk-` key: `sk-` followed by a run of at least 40, skipping only
/// the occurrences where `sk-` is the start of the Anthropic `sk-ant-` shape.
fn contains_openai_style_key(content: &str) -> bool {
    const PREFIX: &str = "sk-";
    let bytes = content.as_bytes();
    let mut from = 0;
    while let Some(rel) = content[from..].find(PREFIX) {
        let at = from + rel;
        let after = at + PREFIX.len();
        if !content[after..].starts_with("ant-") && token_run_len(bytes, after) >= 40 {
            return true;
        }
        from = after;
    }
    false
}

/// Length of an unbroken run of letters and digits only — no `_` or `-`.
fn alnum_run_len(bytes: &[u8], start: usize) -> usize {
    let mut index = start;
    while index < bytes.len() && bytes[index].is_ascii_alphanumeric() {
        index += 1;
    }
    index - start
}

/// A prefix followed by a run of letters and digits with NO separators, which is
/// the exact shape of the modern provider tokens. Being stricter than
/// [`contains_prefixed_token`] is what lets these prefixes be matched at all:
/// `hf_` with the looser matcher would also fire on a long snake_case identifier
/// like `hf_transfer_enable_environment_variable`, block a clean file and teach
/// the reader to distrust the gate.
fn contains_prefixed_alnum_token(content: &str, prefix: &str, min_run: usize) -> bool {
    let bytes = content.as_bytes();
    let mut from = 0;
    while let Some(rel) = content[from..].find(prefix) {
        let at = from + rel;
        let start = at + prefix.len();
        let run = alnum_run_len(bytes, start);
        // The run must END the token too: a trailing `_` or `-` means this was an
        // identifier that merely began with the prefix.
        let ends_cleanly = bytes
            .get(start + run)
            .is_none_or(|byte| !matches!(byte, b'_' | b'-'));
        if run >= min_run && ends_cleanly {
            return true;
        }
        from = start;
    }
    false
}

/// Split a line into the words an identifier is made of, across `_`, `-`, any
/// punctuation, AND camelCase boundaries, so `AZURE_OPENAI_KEY`, `apiKey` and
/// `api-key` all yield the word `key` while `monkeyPatch` and `keyboard` do not.
fn identifier_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_was_lower = false;
    for character in line.chars() {
        if character.is_ascii_alphanumeric() {
            if character.is_ascii_uppercase() && previous_was_lower && !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            current.push(character.to_ascii_lowercase());
            previous_was_lower = character.is_ascii_lowercase() || character.is_ascii_digit();
        } else {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous_was_lower = false;
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Words distinctive enough that merely appearing on the line is suspicious.
/// This is the vocabulary this gate always had, minus the ones the assignment
/// rule below now covers better: `apikey` as a substring also lives inside
/// `apiKeyHeaderValueFactory`, while `apiKey = ...` is caught by `key` being
/// the name something is assigned to.
const SECRET_PHRASES: [&str; 6] = [
    "secret",
    "password",
    "passwd",
    "passphrase",
    "credential",
    "private_key",
];

/// Words too ordinary to flag on sight, which only matter as the NAME something
/// is assigned to. `key` appears in `Object.keys(...)` and in
/// `apiKeyHeaderValueFactory`; it means a credential in `AZURE_OPENAI_KEY=...`.
const ASSIGNED_SECRET_WORDS: [&str; 10] = [
    "key",
    "keys",
    "token",
    "tokens",
    "auth",
    "authorization",
    "bearer",
    "pat",
    "dsn",
    "cookie",
];

/// Whether a line names something that holds a credential.
///
/// The previous vocabulary knew `api_key` but not `key`, so a field called
/// `AZURE_OPENAI_KEY` was not considered secret-named at all. Widening it to
/// bare words on their own refused `Object.keys(configurationValues)` instead,
/// which matters just as much: this gate REFUSES a file rather than redacting
/// it, so an over-eager rule makes the feature useless.
///
/// What separates them is not the word but the shape. A credential is ASSIGNED.
/// `key` before an `=` or a `:` is a field holding something; `keys` before a
/// `(` is a function call, and the last word before the `=` in
/// `apiKeyHeaderValueFactory = ...` is `factory`.
fn names_a_secret(line: &str) -> bool {
    let lower = line.to_lowercase();
    if SECRET_PHRASES.iter().any(|phrase| lower.contains(phrase)) {
        return true;
    }
    for (index, character) in line.char_indices() {
        if character != '=' && character != ':' {
            continue;
        }
        // `==` is a comparison, and `::` is a path separator.
        if line[index + character.len_utf8()..].starts_with(character) {
            continue;
        }
        if identifier_words(&line[..index])
            .last()
            .is_some_and(|word| ASSIGNED_SECRET_WORDS.contains(&word.as_str()))
        {
            return true;
        }
    }
    false
}

/// A value long enough to be a credential. Deliberately permissive, and it can
/// afford to be: [`names_a_secret`] has already established that this line
/// ASSIGNS something to a credential-shaped name, so there is nothing left to
/// guess about the value. An earlier attempt to judge the value instead - does
/// it mix letters with digits, does it have camelCase seams - could separate
/// `configurationValues` from `AbCdEfGhIjKlMnOp` but not from
/// `apiKeyHeaderValueFactory`, and every rule of that kind trades a refusal for
/// a miss. This one does not have to.
fn looks_like_a_credential(token: &str) -> bool {
    let alnum = token.chars().filter(|c| c.is_ascii_alphanumeric()).count();
    token.len() >= 16 && alnum >= 12
}

/// `scheme://user:password@host` — a connection string carrying its own
/// credentials, which is how a database password most often reaches a file.
fn contains_credential_url(content: &str) -> bool {
    let mut from = 0;
    while let Some(rel) = content[from..].find("://") {
        let at = from + rel + 3;
        let rest = &content[at..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | ')'))
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some(marker) = authority.find('@') {
            let userinfo = &authority[..marker];
            // A bare `user@host` carries no credential; a password does.
            if let Some(colon) = userinfo.find(':') {
                let password = &userinfo[colon + 1..];
                if password.len() >= 4 && !password.contains('/') {
                    return true;
                }
            }
        }
        from = at;
    }
    false
}

/// `Authorization: Bearer <token>` and the Basic form, wherever they appear —
/// a request example pasted into a file carries a real credential just as a
/// config line does.
fn contains_authorization_header(content: &str) -> bool {
    let lower = content.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for scheme in ["bearer ", "basic "] {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(scheme) {
            let at = from + rel + scheme.len();
            if token_run_len(bytes, at) >= 16 {
                return true;
            }
            from = at;
        }
    }
    false
}

/// A JSON Web Token: three base64url segments, the first of which is the
/// base64 of `{"alg`. Distinctive enough to match on sight.
fn contains_jwt(content: &str) -> bool {
    let bytes = content.as_bytes();
    let mut from = 0;
    while let Some(rel) = content[from..].find("eyJ") {
        let at = from + rel;
        let header = token_run_len(bytes, at);
        let mut cursor = at + header;
        let mut segments = 1;
        while bytes.get(cursor) == Some(&b'.') {
            let run = token_run_len(bytes, cursor + 1);
            if run < 8 {
                break;
            }
            cursor += 1 + run;
            segments += 1;
        }
        if header >= 12 && segments >= 3 {
            return true;
        }
        from = at + 3;
    }
    false
}

/// A gitleaks-style scan for high-signal secrets. Hard-block on any hit. Conservative by
/// design: better to refuse a clean file than to leak a credential the user didn't notice.
pub(crate) fn secret_reasons(content: &str) -> Vec<String> {
    let mut reasons = Vec::new();
    let add = |label: &str, reasons: &mut Vec<String>| {
        let msg = format!("Looks like it contains a {label}.");
        if !reasons.contains(&msg) {
            reasons.push(msg);
        }
    };
    if content.contains("-----BEGIN") && content.contains("PRIVATE KEY") {
        add("private key block", &mut reasons);
    }
    if contains_prefixed_token(content, "sk-ant-", 20) {
        add("Anthropic API key", &mut reasons);
    }
    if contains_prefixed_token(content, "ghp_", 30)
        || contains_prefixed_token(content, "github_pat_", 30)
    {
        add("GitHub token", &mut reasons);
    }
    if contains_prefixed_token(content, "sk_live_", 16)
        || contains_prefixed_token(content, "rk_live_", 16)
    {
        add("Stripe secret key", &mut reasons);
    }
    if contains_prefixed_token(content, "xoxb-", 10)
        || contains_prefixed_token(content, "xoxp-", 10)
    {
        add("Slack token", &mut reasons);
    }
    if contains_prefixed_token(content, "AKIA", 16) {
        add("AWS access key", &mut reasons);
    }
    if contains_prefixed_token(content, "AIza", 30) {
        add("Google API key", &mut reasons);
    }
    // The GitHub families beyond a personal token: app, OAuth and user-to-server.
    if contains_prefixed_alnum_token(content, "ghs_", 30)
        || contains_prefixed_alnum_token(content, "gho_", 30)
        || contains_prefixed_alnum_token(content, "ghu_", 30)
        || contains_prefixed_alnum_token(content, "ghr_", 30)
    {
        add("GitHub token", &mut reasons);
    }
    if contains_prefixed_alnum_token(content, "hf_", 30) {
        add("Hugging Face token", &mut reasons);
    }
    if contains_prefixed_token(content, "glpat-", 18) {
        add("GitLab token", &mut reasons);
    }
    if contains_prefixed_alnum_token(content, "npm_", 30) {
        add("npm token", &mut reasons);
    }
    if contains_prefixed_alnum_token(content, "gsk_", 40) {
        add("Groq API key", &mut reasons);
    }
    if contains_prefixed_token(content, "xai-", 40) {
        add("xAI API key", &mut reasons);
    }
    if contains_prefixed_alnum_token(content, "dop_v1_", 60) {
        add("DigitalOcean token", &mut reasons);
    }
    if contains_credential_url(content) {
        add("connection string with a password in it", &mut reasons);
    }
    if contains_authorization_header(content) {
        add("hard-coded Authorization header", &mut reasons);
    }
    if contains_jwt(content) {
        add("signed token (JWT)", &mut reasons);
    }
    // OpenAI-style: sk- followed by a long run. Only the occurrences that are the
    // Anthropic sk-ant- shape are skipped (handled above); an illustrative sk-ant-
    // elsewhere in the file must not switch this rule off for a real sk- key.
    if contains_openai_style_key(content) {
        add("API key", &mut reasons);
    }
    // Generic: an assignment of a long token to a secret-named field. This is the
    // rule that covers the providers nobody enumerated, so what counts as a
    // secret-sounding NAME matters more than any single prefix above.
    for raw in content.lines() {
        let line = raw.trim();
        if !names_a_secret(line) {
            continue;
        }
        // Check EVERY token on the line, not just the value after the first '='/':' — a
        // single-line JSON like `{"x":"y","api_key":"sk-..."}` hides the secret behind several
        // separators. Split on the usual separators/quotes/brackets and flag any long alnum run.
        let has_long_token = line
            .split(|c: char| {
                matches!(
                    c,
                    '=' | ':' | ',' | ';' | '"' | '\'' | '`' | '{' | '}' | '(' | ')' | '[' | ']'
                ) || c.is_whitespace()
            })
            .any(|token| looks_like_a_credential(token.trim_matches(['"', '\'', '`'].as_ref())));
        if has_long_token {
            add("hard-coded secret value", &mut reasons);
            break;
        }
    }
    reasons
}

/// The tool folders that share the agent-file conventions, mirroring the list
/// the file tree uses in `apps/desktop/src/ai-tool-files.ts`. A test pins the
/// two lists together, because they describe the same external convention and a
/// tool added to one belongs in the other.
const AGENT_TOOL_DIRS: [(&str, &str); 12] = [
    (".claude", "Claude Code"),
    (".codex", "ChatGPT"),
    (".cursor", "Cursor"),
    (".antigravity", "Gemini / Antigravity"),
    (".gemini", "Gemini / Antigravity"),
    (".copilot", "GitHub Copilot"),
    (".opencode", "OpenCode"),
    (".hermes", "Hermes"),
    (".openclaw", "openclaw"),
    (".nemoclaw", "NemoClaw"),
    (".omp", "Oh My Pi"),
    (".agents", "Agent Skills (shared)"),
];

/// What a file IS to the agent that reads it, when its path says so.
///
/// This app knows something a general-purpose model does not: that a file at
/// `.claude/agents/reviewer.md` is a subagent definition, not just Markdown.
/// Without this the prompt said "explain this markdown file named reviewer.md"
/// and the answer described the prose. Saying what the file is for turns the
/// same answer into one about the agent's behaviour, which is the whole reason
/// to ask this app rather than paste the text somewhere else.
///
/// Path-only and offline: nothing here reads the file or changes what is sent.
fn agent_file_role(path: &Path) -> Option<String> {
    let lower = format!("/{}", path.to_string_lossy().replace('\\', "/")).to_lowercase();
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let tool = AGENT_TOOL_DIRS
        .iter()
        .find(|(dir, _)| lower.contains(&format!("/{dir}/")))
        .map(|(_, tool)| *tool);

    if let Some(tool) = tool {
        if let Some(rest) = lower.split_once("/skills/").map(|(_, rest)| rest) {
            let skill = rest.split('/').next().unwrap_or_default();
            if name == "skill.md" {
                return Some(format!(
                    "a {tool} skill: a packaged capability the agent loads on demand when a task matches its description"
                ));
            }
            if !skill.is_empty() && rest.contains('/') {
                return Some(if RUNNABLE_SKILL_FILE.iter().any(|e| name.ends_with(e)) {
                    format!("a script inside the {tool} skill `{skill}`, which the agent RUNS when it uses that skill")
                } else {
                    format!("reference material inside the {tool} skill `{skill}`, pulled in on demand rather than always in context")
                });
            }
        }
        if lower.contains("/agents/") && name.ends_with(".md") {
            return Some(format!("a {tool} subagent definition: an isolated assistant the agent delegates a side task to, which returns a summary"));
        }
        if lower.contains("/commands/") && name.ends_with(".md") {
            return Some(format!(
                "a {tool} slash command: a saved prompt invoked as /name"
            ));
        }
        if lower.contains("/rules/") && name.ends_with(".md") {
            return Some(format!(
                "a {tool} rule: a constraint re-applied to the agent, including after its context is compacted"
            ));
        }
        if lower.contains("/hooks/") {
            return Some(format!("a {tool} hook: a command that fires on a lifecycle event and RUNS outside the agent's reasoning"));
        }
        if lower.contains("/.claude/") && lower.contains("/output-styles/") {
            return Some("a Claude Code output style, which REPLACES the agent's system prompt and is the strongest steering there is".to_string());
        }
        if lower.contains("/.claude/") && (name == "settings.json" || name == "settings.local.json")
        {
            return Some("Claude Code settings, including hooks — hook entries RUN shell commands on events, so this file can execute code".to_string());
        }
        if lower.contains("/.claude/") && lower.contains("/memory/") && name.ends_with(".md") {
            return Some(
                "something Claude wrote down about this project and recalls in later sessions"
                    .to_string(),
            );
        }
    }

    match name.as_str() {
        "claude.md" | "claude.local.md" => Some(
            "Claude Code's project memory: rules, layout and conventions loaded into every response"
                .to_string(),
        ),
        "agents.md" | "agents.override.md" => {
            Some("project instructions under the AGENTS.md convention, read by several agents".to_string())
        }
        "gemini.md" => Some("project instructions for the Gemini CLI and Antigravity".to_string()),
        "copilot-instructions.md" => {
            Some("repository instructions GitHub Copilot prepends to its prompts".to_string())
        }
        _ => None,
    }
}

const RUNNABLE_SKILL_FILE: [&str; 9] = [
    ".py", ".mjs", ".cjs", ".js", ".ts", ".sh", ".bash", ".ps1", ".bat",
];

fn language_of(path: &Path) -> String {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => "Rust",
        "ts" | "tsx" => "TypeScript",
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
        "py" => "Python",
        "go" => "Go",
        "java" => "Java",
        "rb" => "Ruby",
        "php" => "PHP",
        "c" | "h" => "C",
        "cpp" | "cc" | "hpp" => "C++",
        "cs" => "C#",
        "swift" => "Swift",
        "kt" | "kts" => "Kotlin",
        "sh" | "bash" => "Shell",
        "sql" => "SQL",
        "html" => "HTML",
        "css" => "CSS",
        "json" => "JSON",
        "toml" => "TOML",
        "yaml" | "yml" => "YAML",
        "md" => "Markdown",
        _ => "code",
    }
    .to_string()
}

/// Decode a (capped) byte buffer to text. Honors a UTF-16 BOM (LE/BE) by decoding to proper
/// UTF-8, so the scanned text is the SAME logical text the model reads. Otherwise treats it as
/// UTF-8 (lossy): a UTF-16 file WITHOUT a BOM, or a binary file, keeps its interleaved NUL bytes
/// here — the caller's NUL guard then refuses it. This closes the evasion where a UTF-16 secret
/// (s\0k\0-\0a\0n\0t…) hid from the ASCII substring scanner while still being transmitted.
fn decode_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Open a file whose bytes may be sent to a provider. The path checks run before this call,
/// so the open itself must refuse a file (or a parent folder) that became a link, junction
/// or online-only placeholder since then, and must never recall cloud content — the same
/// proof the scanner uses.
fn open_for_send(path: &Path) -> Result<fs::File, String> {
    hangar_fs::open_local_file_no_recall(path)
        .map_err(|err| format!("Could not open the file: {err}"))
}

/// Read a file ONCE and decode it. Returns `(bytes_to_send, bytes_to_scan)`: the send window is
/// the first `READ_CAP` bytes; the scan window reads a little further so a secret token straddling
/// the cap is still detected (only the send window ever leaves). Decoding is BOM-aware so the
/// scanned text equals the sent text — no second read and no lossy-encoding gap can diverge them.
fn read_capped_for_send(path: &Path) -> Result<(String, String), String> {
    let file = open_for_send(path)?;
    let mut buffer = Vec::new();
    file.take(READ_CAP + SCAN_OVERLAP)
        .read_to_end(&mut buffer)
        .map_err(|err| format!("Could not read the file: {err}"))?;
    let send_len = buffer.len().min(READ_CAP as usize);
    let send = decode_text(&buffer[..send_len]);
    let scan = decode_text(&buffer);
    Ok((send, scan))
}

/// Read + decode a file once and run the full CONTENT gate. Returns `(block_reasons, text_to_send)`
/// — empty reasons mean the send is allowed. Both the preview (cost) and the real send call this,
/// so they can never disagree. A NUL byte in the decoded scan window means a binary or
/// non-UTF-8/UTF-16 file (a UTF-16 file without a BOM keeps its NULs): refuse it — the model
/// cannot explain binary, and a secret could otherwise hide between the NULs.
fn gate_file_content(path: &Path) -> Result<(Vec<String>, String), String> {
    let (send, scan) = read_capped_for_send(path)?;
    if scan.contains('\0') {
        return Ok((
            vec!["This file is binary or not UTF-8/UTF-16 text, so it is never sent.".to_string()],
            send,
        ));
    }
    Ok((secret_reasons(&scan), send))
}

/// Walkthroughs map the complete bounded file locally, then send only selected
/// sections. The complete text is scanned before any section can leave, so a
/// secret beyond the first provider batch cannot be bypassed by selecting an
/// earlier clean section.
fn gate_walkthrough_content(path: &Path) -> Result<(Vec<String>, String), String> {
    let file = open_for_send(path)?;
    let mut buffer = Vec::new();
    file.take(WALKTHROUGH_FILE_CAP + 1)
        .read_to_end(&mut buffer)
        .map_err(|err| format!("Could not read the file: {err}"))?;
    if buffer.len() > WALKTHROUGH_FILE_CAP as usize {
        return Ok((
            vec![format!(
                "This file is larger than {} MiB, so Code Hangar will not build an incomplete walkthrough.",
                WALKTHROUGH_FILE_CAP / 1024 / 1024
            )],
            String::new(),
        ));
    }
    let content = decode_text(&buffer);
    if content.contains('\0') {
        return Ok((
            vec!["This file is binary or not UTF-8/UTF-16 text, so it is never sent.".to_string()],
            content,
        ));
    }
    Ok((secret_reasons(&content), content))
}

#[derive(Debug, Clone)]
struct WalkthroughSectionContent {
    summary: AiWalkthroughSection,
    content: String,
}

#[derive(Debug, Clone)]
struct WalkthroughMaterial {
    blocked: Vec<String>,
    language: String,
    sections: Vec<WalkthroughSectionContent>,
    source_chars: u64,
    truncated: bool,
}

/// Rust parity for the frontend's `hashSnippet`: djb2 over JavaScript UTF-16
/// code units. Keeping one algorithm on both sides makes an anchor stable for
/// non-ASCII selections too; the backend still derives the trusted hash.
pub(crate) fn hash_snippet(text: &str) -> String {
    let mut hash = 5_381_u32;
    for unit in text.encode_utf16() {
        hash = hash.wrapping_mul(33).wrapping_add(u32::from(unit));
    }
    format!("{hash:x}")
}

fn compact_heading(line: &str) -> String {
    let cleaned = line
        .trim()
        .trim_start_matches('#')
        .trim()
        .trim_end_matches(['{', ':'])
        .trim();
    let title: String = cleaned.chars().take(72).collect();
    if title.is_empty() {
        "File section".to_string()
    } else {
        title
    }
}

fn section_heading(language: &str, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
        return None;
    }
    if language == "Markdown" && trimmed.starts_with('#') {
        return Some(compact_heading(trimmed));
    }
    if matches!(language, "TOML" | "YAML")
        && ((trimmed.starts_with('[') && trimmed.ends_with(']'))
            || (!line.starts_with(char::is_whitespace) && trimmed.ends_with(':')))
    {
        return Some(compact_heading(trimmed));
    }
    if language == "JSON"
        && !line.starts_with(char::is_whitespace)
        && trimmed.starts_with('"')
        && trimmed.contains("\":")
    {
        return Some(compact_heading(trimmed.trim_matches([',', '"'])));
    }

    let lower = trimmed.to_ascii_lowercase();
    let is_heading = match language {
        "Rust" => [
            "fn ",
            "pub fn ",
            "pub(crate) fn ",
            "struct ",
            "pub struct ",
            "enum ",
            "pub enum ",
            "impl ",
            "trait ",
            "pub trait ",
            "mod ",
            "pub mod ",
        ]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix)),
        "TypeScript" | "JavaScript" => [
            "function ",
            "async function ",
            "export function ",
            "export async function ",
            "class ",
            "export class ",
            "interface ",
            "export interface ",
            "type ",
            "export type ",
        ]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix)),
        "Python" => {
            trimmed.starts_with("def ")
                || trimmed.starts_with("async def ")
                || trimmed.starts_with("class ")
        }
        "Go" => trimmed.starts_with("func ") || trimmed.starts_with("type "),
        "Java" | "C#" | "C++" | "C" | "Kotlin" | "Swift" | "PHP" => {
            [" class ", " interface ", " enum ", " struct "]
                .iter()
                .any(|needle| format!(" {lower} ").contains(needle))
                || (trimmed.ends_with('{') && trimmed.contains('(') && trimmed.contains(')'))
        }
        "HTML" => [
            "<head", "<body", "<main", "<section", "<article", "<nav", "<footer",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix)),
        "CSS" => trimmed.ends_with('{') && !trimmed.starts_with('@'),
        "SQL" => [
            "create ", "select ", "insert ", "update ", "delete ", "with ",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix)),
        _ => false,
    };
    is_heading.then(|| compact_heading(trimmed))
}

fn sectionize_content(language: &str, content: &str) -> Vec<WalkthroughSectionContent> {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let total_chars = content.chars().count();
    let target_chars = total_chars
        .div_ceil(WALKTHROUGH_TARGET_SECTIONS)
        .clamp(1, WALKTHROUGH_SECTION_MAX_CHARS);
    let mut sections = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0_usize;
    let mut start_line = 1_u64;
    let mut end_line = 1_u64;
    let mut title = "Start of file".to_string();
    let mut part = 1_usize;

    for (line_index, line) in lines.iter().enumerate() {
        let line_number = line_index as u64 + 1;
        if let Some(heading) = section_heading(language, line) {
            if !current.is_empty() && current_chars >= target_chars {
                push_walkthrough_section(
                    &mut sections,
                    std::mem::take(&mut current),
                    start_line,
                    end_line,
                    &title,
                    part,
                );
                current_chars = 0;
                start_line = line_number;
                title = heading;
                part = 1;
            } else if current.is_empty() {
                start_line = line_number;
                title = heading;
                part = 1;
            }
        }

        let mut remainder = *line;
        while !remainder.is_empty() {
            if current.is_empty() {
                start_line = line_number;
            }
            let available = WALKTHROUGH_SECTION_MAX_CHARS.saturating_sub(current_chars);
            if available == 0 {
                push_walkthrough_section(
                    &mut sections,
                    std::mem::take(&mut current),
                    start_line,
                    end_line,
                    &title,
                    part,
                );
                current_chars = 0;
                start_line = line_number;
                part += 1;
                continue;
            }
            let split = remainder
                .char_indices()
                .nth(available)
                .map(|(index, _)| index)
                .unwrap_or(remainder.len());
            let (piece, rest) = remainder.split_at(split);
            current.push_str(piece);
            current_chars += piece.chars().count();
            end_line = line_number;
            remainder = rest;
            if !remainder.is_empty() {
                push_walkthrough_section(
                    &mut sections,
                    std::mem::take(&mut current),
                    start_line,
                    end_line,
                    &title,
                    part,
                );
                current_chars = 0;
                start_line = line_number;
                part += 1;
            }
        }
    }
    if !current.is_empty() {
        push_walkthrough_section(&mut sections, current, start_line, end_line, &title, part);
    }
    sections
}

fn push_walkthrough_section(
    sections: &mut Vec<WalkthroughSectionContent>,
    content: String,
    line_start: u64,
    line_end: u64,
    title: &str,
    part: usize,
) {
    if content.is_empty() {
        return;
    }
    let snippet_hash = hash_snippet(&content);
    let display_title = if part == 1 {
        title.to_string()
    } else {
        format!("{title}, part {part}")
    };
    let id_hash =
        blake3::hash(format!("{line_start}:{line_end}:{snippet_hash}").as_bytes()).to_hex();
    let id = format!("s{}-{}", line_start, &id_hash[..10]);
    let send_chars = content.chars().count() as u64;
    let context_bytes = format!(
        "\n[section:{id}] {display_title} (lines {line_start}-{line_end})\n```\n{content}\n```\n"
    )
    .len() as u64;
    sections.push(WalkthroughSectionContent {
        summary: AiWalkthroughSection {
            id,
            title: display_title,
            start_line: line_start,
            end_line: line_end,
            snippet_hash,
            send_chars,
            context_bytes,
            est_tokens: send_chars.div_ceil(4),
        },
        content,
    });
}

fn default_walkthrough_selection(sections: &[WalkthroughSectionContent]) -> Vec<String> {
    let mut used = "Grounded file sections\n".len() as u64;
    sections
        .iter()
        .take_while(|section| {
            let next = used.saturating_add(section.summary.context_bytes);
            if next > READ_CAP {
                return false;
            }
            used = next;
            true
        })
        .map(|section| section.summary.id.clone())
        .collect()
}

fn compose_walkthrough_context(
    sections: &[WalkthroughSectionContent],
    selected_ids: &[String],
) -> Result<String, String> {
    let wanted: HashSet<&str> = selected_ids.iter().map(String::as_str).collect();
    if !wanted.is_empty()
        && wanted
            .iter()
            .any(|id| !sections.iter().any(|section| section.summary.id == *id))
    {
        return Err(
            "One or more walkthrough sections are stale. Reload the file sections.".to_string(),
        );
    }
    let selected: Vec<&WalkthroughSectionContent> = sections
        .iter()
        .filter(|section| wanted.is_empty() || wanted.contains(section.summary.id.as_str()))
        .collect();
    if selected.is_empty() {
        return Err("Select at least one file section.".to_string());
    }
    let mut output = String::from("Grounded file sections\n");
    for section in selected {
        output.push_str(&format!(
            "\n[section:{}] {} (lines {}-{})\n```\n{}\n```\n",
            section.summary.id,
            section.summary.title,
            section.summary.start_line,
            section.summary.end_line,
            section.content
        ));
        if output.len() > READ_CAP as usize {
            return Err(
                "Those sections exceed the 60 KiB walkthrough limit. Select fewer sections."
                    .to_string(),
            );
        }
    }
    Ok(output)
}

fn walkthrough_material(path: &Path) -> Result<WalkthroughMaterial, String> {
    let language = language_of(path);
    if let Some(reason) = sensitive_path_reason(path) {
        return Ok(WalkthroughMaterial {
            blocked: vec![reason],
            language,
            sections: Vec::new(),
            source_chars: 0,
            truncated: false,
        });
    }
    if !path.is_file() {
        return Ok(WalkthroughMaterial {
            blocked: vec!["That file no longer exists.".to_string()],
            language,
            sections: Vec::new(),
            source_chars: 0,
            truncated: false,
        });
    }
    let file_len = path.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let (blocked, content) = gate_walkthrough_content(path)?;
    if !blocked.is_empty() {
        return Ok(WalkthroughMaterial {
            blocked,
            language,
            sections: Vec::new(),
            source_chars: 0,
            truncated: file_len > WALKTHROUGH_FILE_CAP,
        });
    }
    let source_chars = content.chars().count() as u64;
    if content.trim().is_empty() {
        return Ok(WalkthroughMaterial {
            blocked: vec!["This file is empty, so there is nothing to walk through.".to_string()],
            language,
            sections: Vec::new(),
            source_chars,
            truncated: false,
        });
    }
    let sections = sectionize_content(&language, &content);
    Ok(WalkthroughMaterial {
        blocked: Vec::new(),
        language,
        source_chars,
        truncated: false,
        sections,
    })
}

pub(crate) fn ai_walkthrough_preview_for_path(path: &str) -> Result<AiWalkthroughPreview, String> {
    let material = walkthrough_material(Path::new(path))?;
    if !material.blocked.is_empty() {
        return Ok(AiWalkthroughPreview {
            blocked: material.blocked,
            language: material.language,
            sections: Vec::new(),
            default_section_ids: Vec::new(),
            send_chars: 0,
            est_tokens: 0,
            source_chars: material.source_chars,
            max_batch_bytes: READ_CAP,
            truncated: material.truncated,
        });
    }
    let default_section_ids = default_walkthrough_selection(&material.sections);
    let context = compose_walkthrough_context(&material.sections, &default_section_ids)?;
    let send_chars = context.chars().count() as u64;
    Ok(AiWalkthroughPreview {
        blocked: Vec::new(),
        language: material.language,
        sections: material
            .sections
            .into_iter()
            .map(|section| section.summary)
            .collect(),
        default_section_ids,
        send_chars,
        est_tokens: send_chars.div_ceil(4),
        source_chars: material.source_chars,
        max_batch_bytes: READ_CAP,
        truncated: material.truncated,
    })
}

fn walkthrough_system_prompt(level: &str) -> String {
    let base = "You are a read-only code-reading tutor. Explain only the supplied file sections, in their given order. For each section, copy its exact `[section:id]` marker onto its own line, then give: `purpose`, `how to read it`, and `terms` as short bullet lists. Ground every statement in visible code. Define jargon briefly. Do not propose edits, output replacement code or patches, execute anything, or invent missing project behaviour.";
    if level == "engineer" {
        format!("{base} Be concise and technically precise.")
    } else {
        format!("{base} The reader is a beginner who used AI to build the project; use plain, concrete language.")
    }
}

pub(crate) fn ai_walkthrough_file_for_path(
    path: &str,
    section_ids: &[String],
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let material = walkthrough_material(Path::new(path))?;
    if !material.blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            material.blocked.join(" ")
        ));
    }
    let context = compose_walkthrough_context(&material.sections, section_ids)?;
    let secrets = secret_reasons(&context);
    if !secrets.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            secrets.join(" ")
        ));
    }
    let system = walkthrough_system_prompt(level);
    let source = RemoteContentSource::path("walkthrough of inventoried local file", path);
    after_native_content_confirmation(config, &system, &context, MAX_TOKENS, &source, || {
        hangar_ai::explain(config, &system, &context, MAX_TOKENS)
    })
}

fn follow_up_context(
    path: &Path,
    section_id: &str,
    history: &[(String, String)],
    question: &str,
) -> Result<(String, String), String> {
    let question = question.trim();
    if question.is_empty() || question.chars().count() > FOLLOW_UP_QUESTION_MAX_CHARS {
        return Err("Ask one question of at most 600 characters.".to_string());
    }
    if history.len() >= 3 {
        return Err("This follow-up reached its three-turn limit.".to_string());
    }
    let material = walkthrough_material(path)?;
    if !material.blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            material.blocked.join(" ")
        ));
    }
    let selected = material
        .sections
        .iter()
        .find(|section| section.summary.id == section_id)
        .ok_or_else(|| "That walkthrough section is stale. Reload the sections.".to_string())?;
    let mut context = format!(
        "[section:{}] {} (lines {}-{})\n```\n{}\n```\n",
        selected.summary.id,
        selected.summary.title,
        selected.summary.start_line,
        selected.summary.end_line,
        selected.content
    );
    for (index, (prior_question, prior_answer)) in history.iter().enumerate() {
        context.push_str(&format!(
            "\nPrior turn {}\nQuestion: {}\nAnswer: {}\n",
            index + 1,
            prior_question,
            prior_answer
        ));
    }
    context.push_str(&format!("\nCurrent question: {question}"));
    if context.len() > READ_CAP as usize {
        return Err("This follow-up context exceeds the 60 KiB send limit.".to_string());
    }
    let secrets = secret_reasons(&context);
    if !secrets.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            secrets.join(" ")
        ));
    }
    Ok((context, material.language))
}

pub(crate) fn ai_follow_up_preview_for_path(
    path: &str,
    section_id: &str,
    history: &[(String, String)],
    question: &str,
) -> Result<AiExplainPreview, String> {
    let (context, language) = follow_up_context(Path::new(path), section_id, history, question)?;
    let send_chars = context.chars().count();
    Ok(AiExplainPreview {
        blocked: Vec::new(),
        send_chars,
        est_tokens: (send_chars as u64).div_ceil(4),
        language,
    })
}

fn follow_up_system_prompt(level: &str) -> String {
    let base = "You are answering a bounded follow-up about one supplied file section. Answer only the current question, using the section and prior turns as evidence. If the answer is not visible, say what is unknown. Do not propose or output edits, replacement code, commands, or patches, and do not claim to have executed anything.";
    if level == "engineer" {
        format!("{base} Use precise software terminology.")
    } else {
        format!("{base} Use short, plain language and define unavoidable jargon.")
    }
}

pub(crate) fn ai_follow_up_for_path(
    path: &str,
    section_id: &str,
    history: &[(String, String)],
    question: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let (context, _) = follow_up_context(Path::new(path), section_id, history, question)?;
    let system = follow_up_system_prompt(level);
    let source =
        RemoteContentSource::path("walkthrough follow-up for inventoried local file", path);
    after_native_content_confirmation(
        config,
        &system,
        &context,
        FOLLOW_UP_MAX_TOKENS,
        &source,
        || hangar_ai::explain(config, &system, &context, FOLLOW_UP_MAX_TOKENS),
    )
}

/// Full, non-truncated bytes for anchored notes. A note is local-only, but the
/// same protected/sensitive/secret policy is used so a transient reveal cannot
/// become a durable code copy in the catalog.
pub(crate) fn annotation_source_for_path(path: &str) -> Result<String, String> {
    let path = Path::new(path);
    if let Some(reason) = sensitive_path_reason(path) {
        return Err(reason);
    }
    let file = open_for_send(path)?;
    let mut bytes = Vec::new();
    file.take(READ_CAP + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read the file: {error}"))?;
    if bytes.len() > READ_CAP as usize {
        return Err("Anchored notes are disabled on truncated previews.".to_string());
    }
    let content = decode_text(&bytes);
    if content.contains('\0') {
        return Err("Anchored notes are available only for text files.".to_string());
    }
    let blocked = secret_reasons(&content);
    if !blocked.is_empty() {
        return Err("Anchored notes are disabled on revealed or sensitive previews.".to_string());
    }
    Ok(content)
}

pub(crate) fn unique_snippet_line_range(
    content: &str,
    snippet: &str,
) -> Result<(u64, u64), String> {
    if snippet.trim().is_empty() || snippet.len() > 16 * 1024 || snippet.contains('\0') {
        return Err("Select between 1 byte and 16 KiB of text for an anchored note.".to_string());
    }
    let matches: Vec<usize> = content
        .match_indices(snippet)
        .map(|(index, _)| index)
        .collect();
    if matches.is_empty() {
        return Err("The selected text is no longer present in the file.".to_string());
    }
    if matches.len() > 1 {
        return Err(
            "That exact selection appears more than once. Select a slightly larger unique block."
                .to_string(),
        );
    }
    let start = matches[0];
    let line_start = content[..start]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count() as u64
        + 1;
    let line_end = line_start + snippet.bytes().filter(|byte| *byte == b'\n').count() as u64;
    Ok((line_start, line_end))
}

/// Run the full send-gate for `path`. Never reads a sensitive file's bytes beyond the cap
/// needed to scan, and reports every block reason so the UI can show exactly why.
pub(crate) fn ai_explain_preview_for_path(path: &str) -> Result<AiExplainPreview, String> {
    let p = Path::new(path);
    let language = language_of(p);
    if let Some(reason) = sensitive_path_reason(p) {
        return Ok(AiExplainPreview {
            blocked: vec![reason],
            send_chars: 0,
            est_tokens: 0,
            language,
        });
    }
    if !p.is_file() {
        return Ok(AiExplainPreview {
            blocked: vec!["That file no longer exists.".to_string()],
            send_chars: 0,
            est_tokens: 0,
            language,
        });
    }
    // Use the SAME read+decode+scan path as the real send, so the preview's verdict and the
    // send's verdict can never diverge (same window, same encoding handling, same binary guard).
    let (blocked, send) = gate_file_content(p)?;
    let send_chars = if blocked.is_empty() {
        send.chars().count()
    } else {
        0
    };
    Ok(AiExplainPreview {
        blocked,
        send_chars,
        est_tokens: (send_chars as u64) / 4,
        language,
    })
}

/// The stable persona prompt. It is kept byte-identical per level and sent FIRST so providers'
/// automatic server-side prefix caching (OpenAI and Anthropic both do this) cuts the cost of
/// repeat explains/summaries — provider-agnostic and graceful, with no vendor-specific
/// `cache_control` that could break other Messages-API-compatible servers.
fn system_prompt(level: &str) -> String {
    let base = "You are explaining code to someone who built this project using AI tools and may not know the programming language. Explain in plain, neutral language: what this file does overall, the key pieces and how they fit together, and anything that looks risky, unfinished, or worth double-checking. Be matter-of-fact: no praise, no enthusiasm, no filler, no exclamation marks — do not editorialize about whether the code is good or exciting, just describe what it does. Avoid jargon; when a technical term is unavoidable, define it in one short clause. Never invent behaviour you cannot see in the code.";
    match level {
        "engineer" => format!(
            "{base} The reader is comfortable with software concepts, so be precise and concise."
        ),
        _ => format!("{base} The reader is a beginner; keep it simple and concrete."),
    }
}

fn review_system_prompt(level: &str) -> String {
    let base = "You are a code-review coach for someone who built this project with AI tools. Help the reader inspect the code instead of asking them to trust a verdict. Return short sections using ONLY this concern vocabulary, in this order: `be-careful`, `double-check`, `heads-up`, `what-looks-deliberate`, and `unknowns`. Omit an empty section. Under the first three sections, write concrete questions, cite the visible function, value, branch, or line pattern that prompted each question, and explain in one sentence what could happen if it is wrong. The labels mean: be-careful = credible data-loss/security/correctness harm; double-check = behaviour or failure handling worth verifying; heads-up = lower-impact maintainability or test uncertainty. Cover correctness, failure states, unsafe inputs, data loss, security boundaries, and missing tests only when the code provides evidence. Do not rewrite code, output a patch, claim you ran anything, use rule IDs, pronounce a verdict, or invent project behaviour that is not visible. Format every section as `[label]` on its own line followed by `- ` bullets. Example: `[double-check]` then `- Does parseConfig handle an empty file? Evidence: it calls JSON.parse without a visible fallback. If not, startup could stop on a blank config.`";
    match level {
        "engineer" => format!(
            "{base} Use precise software terminology and distinguish confirmed defects from review questions."
        ),
        _ => format!(
            "{base} Use plain language. Define any unavoidable technical term in a short clause, and phrase every risk as a question the reader can investigate."
        ),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AiReadLens {
    Explain,
    Review,
}

struct GatedPrompt {
    system: String,
    user: String,
    source: RemoteContentSource,
}

fn gated_file_prompt(path: &str, level: &str, lens: AiReadLens) -> Result<GatedPrompt, String> {
    let p = Path::new(path);
    let language = language_of(p);
    if let Some(reason) = sensitive_path_reason(p) {
        return Err(format!("Not sent: {reason} Nothing left your machine."));
    }
    if !p.is_file() {
        return Err("Not sent: that file no longer exists. Nothing left your machine.".to_string());
    }
    let (blocked, content) = gate_file_content(p)?;
    if !blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            blocked.join(" ")
        ));
    }
    let name = p
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    // What this app knows and a general-purpose model does not: that this path
    // is a subagent definition, a skill, a hook. Derived from the path, so it
    // changes the question asked and never what is sent.
    let role = agent_file_role(p)
        .map(|role| format!(" It is {role}."))
        .unwrap_or_default();
    Ok(match lens {
        AiReadLens::Explain => GatedPrompt {
            system: system_prompt(level),
            user: format!(
                "Explain this {language} file named `{name}`.{role}\n\n```\n{content}\n```"
            ),
            source: RemoteContentSource::path("inventoried local file", path),
        },
        AiReadLens::Review => GatedPrompt {
            system: review_system_prompt(level),
            user: format!(
                "Give me a read-only review lens for this {language} file named `{name}`.{role} Ask what I should verify and ground every question in the visible code:\n\n```\n{content}\n```"
            ),
            source: RemoteContentSource::path("inventoried local file", path),
        },
    })
}

fn gated_text_prompt(
    snippet: &str,
    origin_path: &str,
    level: &str,
    lens: AiReadLens,
) -> Result<GatedPrompt, String> {
    let p = Path::new(origin_path);
    if let Some(reason) = sensitive_path_reason(p) {
        return Err(format!("Not sent: {reason} Nothing left your machine."));
    }
    if snippet.trim().is_empty() {
        return Err("Not sent: no text was selected. Nothing left your machine.".to_string());
    }
    if snippet.contains('\0') {
        return Err("Not sent: the selection is not text. Nothing left your machine.".to_string());
    }
    let secrets = secret_reasons(snippet);
    if !secrets.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            secrets.join(" ")
        ));
    }
    let language = language_of(p);
    Ok(match lens {
        AiReadLens::Explain => GatedPrompt {
            system: system_prompt(level),
            user: format!("Explain this {language} snippet:\n\n```\n{snippet}\n```"),
            source: RemoteContentSource::path("selection from inventoried local file", origin_path),
        },
        AiReadLens::Review => GatedPrompt {
            system: review_system_prompt(level),
            user: format!(
                "Give me a read-only review lens for this {language} snippet. Ask what I should verify and ground every question in the visible code:\n\n```\n{snippet}\n```"
            ),
            source: RemoteContentSource::path("selection from inventoried local file", origin_path),
        },
    })
}

fn send_gated_prompt(
    prompt: GatedPrompt,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    after_native_content_confirmation(
        config,
        &prompt.system,
        &prompt.user,
        MAX_TOKENS,
        &prompt.source,
        || hangar_ai::explain(config, &prompt.system, &prompt.user, MAX_TOKENS),
    )
}

fn stream_gated_prompt<F>(
    prompt: GatedPrompt,
    config: &hangar_ai::ProviderConfig,
    on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    after_native_content_confirmation(
        config,
        &prompt.system,
        &prompt.user,
        MAX_TOKENS,
        &prompt.source,
        || hangar_ai::explain_stream(config, &prompt.system, &prompt.user, MAX_TOKENS, on_delta),
    )
}

/// Explain a file with the configured provider after a fresh complete send-gate.
pub(crate) fn ai_explain_file_for_path(
    path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    send_gated_prompt(gated_file_prompt(path, level, AiReadLens::Explain)?, config)
}

pub(crate) fn ai_explain_file_stream_for_path<F>(
    path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
    on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    stream_gated_prompt(
        gated_file_prompt(path, level, AiReadLens::Explain)?,
        config,
        on_delta,
    )
}

pub(crate) fn ai_explain_text_with_config(
    snippet: &str,
    origin_path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    send_gated_prompt(
        gated_text_prompt(snippet, origin_path, level, AiReadLens::Explain)?,
        config,
    )
}

pub(crate) fn ai_explain_text_stream_with_config<F>(
    snippet: &str,
    origin_path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
    on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    stream_gated_prompt(
        gated_text_prompt(snippet, origin_path, level, AiReadLens::Explain)?,
        config,
        on_delta,
    )
}

/// Review an inventoried file using the same read and secret gates as Explain.
pub(crate) fn ai_review_file_for_path(
    path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    send_gated_prompt(gated_file_prompt(path, level, AiReadLens::Review)?, config)
}

pub(crate) fn ai_review_file_stream_for_path<F>(
    path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
    on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    stream_gated_prompt(
        gated_file_prompt(path, level, AiReadLens::Review)?,
        config,
        on_delta,
    )
}

pub(crate) fn ai_review_text_with_config(
    snippet: &str,
    origin_path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    send_gated_prompt(
        gated_text_prompt(snippet, origin_path, level, AiReadLens::Review)?,
        config,
    )
}

pub(crate) fn ai_review_text_stream_with_config<F>(
    snippet: &str,
    origin_path: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
    on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    stream_gated_prompt(
        gated_text_prompt(snippet, origin_path, level, AiReadLens::Review)?,
        config,
        on_delta,
    )
}

pub(crate) fn ai_send_disclosure_for_path(
    path: &str,
    snippet: Option<&str>,
    lens: AiReadLens,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<AiSendDisclosure, String> {
    let prompt = match snippet {
        Some(snippet) => gated_text_prompt(snippet, path, level, lens)?,
        None => gated_file_prompt(path, level, lens)?,
    };
    let disclosure =
        hangar_ai::request_disclosure(config, &prompt.system, &prompt.user, MAX_TOKENS)?;
    let send_chars = disclosure.request_body.chars().count() as u64;
    Ok(AiSendDisclosure {
        method: disclosure.method,
        url: disclosure.url,
        request_body: disclosure.request_body,
        fallback_request_body: disclosure.fallback_request_body,
        transport: disclosure.transport,
        mode: if config.format == hangar_ai::ProviderFormat::CodexOauth {
            "codex"
        } else if config.local {
            "local"
        } else {
            "api"
        }
        .to_string(),
        model: config.model.clone(),
        format: config.format.as_tag().to_string(),
        send_chars,
        est_tokens: send_chars.div_ceil(4),
    })
}

fn selected_change_context(
    change_set: &SessionChangeSet,
    project_root: Option<&Path>,
    file_path: Option<&str>,
    edit_index: Option<usize>,
) -> Result<String, String> {
    let mut output = format!(
        "Recorded local change evidence\nSource: {}\nCoverage: {}\nCoverage note: {}\nTotals: {} files, {} edits, +{} / -{} lines\n",
        change_set.source_kind,
        change_set.coverage.label,
        change_set.coverage.note,
        change_set.files.len(),
        change_set.edit_count,
        change_set.added_lines,
        change_set.removed_lines,
    );

    let path_key = |path: &str| {
        project_root.map_or_else(
            || Some(format!("text:{}", hangar_core::normalize_path(path))),
            |root| {
                super::project_review::authorized_change_path(root, path).map(|authorized| {
                    format!("authorized:{}", super::comparable_local_path(&authorized))
                })
            },
        )
    };

    if file_path.is_some() != edit_index.is_some() {
        return Err(
            "Choose one exact recorded file and one edit from the same fresh recap.".to_string(),
        );
    }

    if let (Some(file_path), Some(edit_index)) = (file_path, edit_index) {
        let selected_key = path_key(file_path).ok_or_else(|| {
            "That recorded file is no longer an authorized local project path.".to_string()
        })?;
        let matching_files = change_set
            .files
            .iter()
            .filter(|file| path_key(&file.path).as_deref() == Some(selected_key.as_str()))
            .collect::<Vec<_>>();
        if matching_files.len() != 1 {
            return Err(
                "That recorded file selection is missing or ambiguous in this fresh bounded recap. Nothing was sent."
                    .to_string(),
            );
        }
        let file = matching_files[0];
        let edit = file.edits.get(edit_index).ok_or_else(|| {
            "That exact recorded edit is no longer available in this fresh bounded recap. Nothing was sent."
                .to_string()
        })?;
        let block = serde_json::to_string_pretty(&serde_json::json!({
            "file": file.path,
            "fileReality": file.reality,
            "editIndex": edit_index,
            "edit": edit,
        }))
        .map_err(|error| format!("Could not prepare recorded changes: {error}"))?;
        if output.len().saturating_add(block.len()).saturating_add(2) > READ_CAP as usize {
            return Err(
                "That exact recorded edit is too large for the bounded AI context. Nothing was sent."
                    .to_string(),
            );
        }
        output.push('\n');
        output.push_str(&block);
        output.push('\n');
        return Ok(output);
    }

    let mut included = 0usize;
    let mut omitted = 0usize;
    for file in &change_set.files {
        for (index, edit) in file.edits.iter().enumerate() {
            let block = serde_json::to_string_pretty(&serde_json::json!({
                "file": file.path,
                "fileReality": file.reality,
                "editIndex": index,
                "edit": edit,
            }))
            .map_err(|error| format!("Could not prepare recorded changes: {error}"))?;
            let required = block.len().saturating_add(2);
            if output.len().saturating_add(required) > READ_CAP as usize {
                omitted += 1;
                continue;
            }
            output.push('\n');
            output.push_str(&block);
            output.push('\n');
            included += 1;
        }
    }
    if included == 0 {
        return Err(
            "This recap has no deterministic edit evidence to explain. Code Hangar will not ask a model to invent a story."
                .to_string(),
        );
    }
    if omitted > 0 {
        output.push_str(&format!(
            "\nBounded context: {omitted} additional recorded edit{} omitted before the 60 KiB send cap.\n",
            if omitted == 1 { " was" } else { "s were" }
        ));
    }
    Ok(output)
}

fn gate_change_context(
    change_set: &SessionChangeSet,
    project_root: Option<&Path>,
    file_path: Option<&str>,
    edit_index: Option<usize>,
) -> Result<String, String> {
    let context = selected_change_context(change_set, project_root, file_path, edit_index)?;
    if context.contains('\0') {
        return Err(
            "Not sent: the recorded change context is not text. Nothing left your machine."
                .to_string(),
        );
    }
    let secrets = secret_reasons(&context);
    if !secrets.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            secrets.join(" ")
        ));
    }
    Ok(context)
}

pub(crate) fn ai_change_set_preview(
    change_set: &SessionChangeSet,
    project_root: Option<&Path>,
    file_path: Option<&str>,
    edit_index: Option<usize>,
) -> Result<AiExplainPreview, String> {
    let context = selected_change_context(change_set, project_root, file_path, edit_index)?;
    let blocked = secret_reasons(&context);
    let send_chars = if blocked.is_empty() {
        context.chars().count()
    } else {
        0
    };
    Ok(AiExplainPreview {
        blocked,
        send_chars,
        est_tokens: (send_chars as u64) / 4,
        language: "Recorded changes".to_string(),
    })
}

fn change_narration_system_prompt(level: &str) -> String {
    let base = "You are helping a non-programmer understand a retrospective record of changes made to their project by AI tools. Use ONLY the supplied local diff evidence, requests, provenance, confidence, coverage and compare-only reality labels. Return short sections in this exact order: `[story]`, `[why]`, `[learn]`, `[unknowns]`; omit only an empty section. Story describes the sequence and files in plain language. Why may connect an edit to its recorded user request, but must not invent intent. Learn teaches one or two concrete code-reading ideas visible in the diff. Unknowns states gaps caused by partial coverage, omitted records, shell activity or drift. Never output code changes, patches, commands, verdicts or claims that anything was executed. Never treat `Applied`, `Reverted`, `Drifted` or `FileMissing` as more than timestamped compare-only evidence.";
    match level {
        "engineer" => format!(
            "{base} Be precise and concise; preserve uncertainty and technical distinctions."
        ),
        _ => format!(
            "{base} Use short sentences and define any unavoidable technical term in one clause."
        ),
    }
}

fn change_learning_system_prompt(level: &str) -> String {
    let base = "You are teaching a non-programmer how to read ONE recorded code change after an AI tool made it. Use only the supplied diff, request, provenance and compare-only reality label. Return short sections in this exact order: `[what-changed]`, `[how-to-read]`, `[why-it-matters]`, `[unknowns]`. Explain added lines, removed lines and surrounding context without inventing missing line numbers or project behaviour. Teach at most two concepts grounded in visible text. Never propose a rewrite, output replacement code, run anything, or claim the recorded request proves intent.";
    match level {
        "engineer" => format!(
            "{base} Use precise software terminology and distinguish evidence from inference."
        ),
        _ => {
            format!("{base} Use simple, concrete language and define each technical term briefly.")
        }
    }
}

fn change_review_system_prompt(level: &str) -> String {
    let base = "You are a read-only review coach for a non-programmer inspecting changes made by AI tools. Use only the supplied local change evidence. Return short sections using ONLY this concern vocabulary, in this order: `[be-careful]`, `[double-check]`, `[heads-up]`, `[what-looks-deliberate]`, `[unknowns]`; omit an empty section. Under the first three, ask grounded questions and cite the visible file, request, added/removed text, provenance, coverage gap or drift label that prompted each question. Be-careful is credible data-loss/security/correctness harm; double-check is behaviour or failure handling worth verifying; heads-up is lower-impact maintenance or test uncertainty. Do not output fixes, patches, commands, rule IDs, verdicts, or claims that tests ran. Preserve uncertainty and never infer unseen code.";
    match level {
        "engineer" => format!("{base} Use precise terminology and separate confirmed evidence from review questions."),
        _ => format!("{base} Use plain language and explain in one sentence what could happen if each concern is real."),
    }
}

pub(crate) fn ai_narrate_change_set(
    change_set: &SessionChangeSet,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let context = gate_change_context(change_set, None, None, None)?;
    let system = change_narration_system_prompt(level);
    let user = format!("Tell the evidence-led story of these recorded changes:\n\n{context}");
    let source = RemoteContentSource::change_set(change_set);
    after_native_content_confirmation(config, &system, &user, MAX_TOKENS, &source, || {
        hangar_ai::explain(config, &system, &user, MAX_TOKENS)
    })
}

pub(crate) fn ai_explain_recorded_change(
    change_set: &SessionChangeSet,
    project_root: &Path,
    file_path: &str,
    edit_index: usize,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let context = gate_change_context(
        change_set,
        Some(project_root),
        Some(file_path),
        Some(edit_index),
    )?;
    let system = change_learning_system_prompt(level);
    let user = format!("Teach me how to read this one recorded change:\n\n{context}");
    let source = RemoteContentSource::change_set(change_set);
    after_native_content_confirmation(config, &system, &user, 900, &source, || {
        hangar_ai::explain(config, &system, &user, 900)
    })
}

pub(crate) fn ai_review_change_set_with_config(
    change_set: &SessionChangeSet,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let context = gate_change_context(change_set, None, None, None)?;
    let system = change_review_system_prompt(level);
    let user = format!("Ask what I should check in these recorded changes:\n\n{context}");
    let source = RemoteContentSource::change_set(change_set);
    after_native_content_confirmation(config, &system, &user, MAX_TOKENS, &source, || {
        hangar_ai::explain(config, &system, &user, MAX_TOKENS)
    })
}

/// The rewrite persona. The model must return ONLY the rewritten content (no commentary, no code
/// fences) so it can be applied verbatim. Kept byte-identical per level for prefix caching.
#[cfg(feature = "agent_automation")]
fn rewrite_system_prompt(level: &str) -> String {
    let base = "You are proposing one small correction to a selected passage for someone who built this project using AI tools. Output ONLY the replacement for the supplied selection: no explanation, no commentary, and no Markdown code fences. Preserve the language, surrounding assumptions and behaviour outside the user's stated intent. Make the smallest change that satisfies the request. Never broaden the change beyond the selected passage.";
    match level {
        "engineer" => {
            format!("{base} The reader is technical; idiomatic, precise edits are appropriate.")
        }
        _ => format!("{base} Keep the changes conservative and easy to follow."),
    }
}

pub(crate) fn rewrite_output_allowance(snippet: &str) -> u32 {
    // Room for an answer about twice as long as the selection, counted so text
    // in languages with one token per character (or accented text) still fits
    // (FN-3): the larger of half its bytes and twice its chars/4, plus 256.
    let by_bytes = (snippet.len() as u64).div_ceil(2);
    let by_chars = estimate_tokens(snippet).saturating_mul(2);
    by_bytes
        .max(by_chars)
        .saturating_add(256)
        .clamp(u64::from(REWRITE_MIN_TOKENS), u64::from(REWRITE_MAX_TOKENS)) as u32
}

/// Why a rewrite answer that stopped at its token allowance is never staged.
const REWRITE_CUT_OFF: &str = "The AI's answer was cut off before it finished, so nothing was staged. Select less text, or ask for a smaller change.";

/// Why a rewrite answer whose wrapper closed and then went on with more text is never staged:
/// the model added words after its answer, or it was cut off after an inner block that the
/// wrapper's closing line really belonged to. Either way the end of the replacement is unknown.
#[cfg(feature = "agent_automation")]
const REWRITE_WENT_ON: &str = "The AI's answer went on after the line that should have ended it, so Code Hangar couldn't tell where the replacement ends. Nothing was staged. Try again, or ask for a smaller change.";

/// A Markdown code fence line: three or more backticks or tildes (after leading spaces), as
/// `(character, length)`. A backtick fence's info string can't hold a backtick (CommonMark),
/// so a line such as ```` ```a``` ```` is not one.
#[cfg(feature = "agent_automation")]
fn fence_opener(line: &str) -> Option<(char, usize)> {
    let text = line.trim_start();
    let fence = text.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = text.chars().take_while(|c| *c == fence).count();
    if length < 3 || (fence == '`' && text[length..].contains('`')) {
        return None;
    }
    Some((fence, length))
}

/// A fence line whose info string names a text format (```` ```markdown ````, ```` ~~~md ````,
/// ```` ```text ````): always a model's wrapper, never a selection's own code block re-spelled.
#[cfg(feature = "agent_automation")]
fn is_text_format_fence(line: &str) -> bool {
    let Some((fence, length)) = fence_opener(line) else {
        return false;
    };
    let info = line.trim_start()[length * fence.len_utf8()..].trim();
    ["markdown", "md", "text"]
        .iter()
        .any(|format| info.eq_ignore_ascii_case(format))
}

/// A fence line with an info string after its fence (```` ```sh ````). A bare fence is the
/// prompt's own wrapper shape, so it never shows on its own which block it opens.
#[cfg(feature = "agent_automation")]
fn fence_has_info(line: &str) -> bool {
    fence_opener(line).is_some_and(|(fence, length)| {
        !line.trim_start()[length * fence.len_utf8()..]
            .trim()
            .is_empty()
    })
}

/// Whether `text` (trimmed) is exactly one fenced code block: its first line opens a block
/// and the first line that closes it, as Markdown reads it, is its last line.
#[cfg(feature = "agent_automation")]
fn is_one_fenced_block(text: &str) -> bool {
    let lines: Vec<&str> = text.trim().lines().collect();
    let Some(fence) = lines.first().and_then(|line| fence_opener(line)) else {
        return false;
    };
    lines
        .iter()
        .skip(1)
        .position(|line| closes_fence(line, fence))
        .is_some_and(|at| at + 2 == lines.len())
}

/// Whether `line` closes a block opened by `fence`: only that character, at least as many,
/// nothing else on the line.
#[cfg(feature = "agent_automation")]
fn closes_fence(line: &str, (fence, length): (char, usize)) -> bool {
    let text = line.trim();
    text.chars().count() >= length && text.chars().all(|c| c == fence)
}

/// How many lines of `text` are Markdown code fence lines (backticks or tildes).
#[cfg(feature = "agent_automation")]
fn fence_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| fence_opener(line).is_some())
        .count()
}

/// The replacement a rewrite answer holds for `selection`, or a refusal (CV-3, DV-6).
///
/// The model is asked to answer with the replacement only, and often wraps it in one code
/// fence. An answer whose first line is a fence (backticks or tildes, three or more, with or
/// without an info string) that the selection doesn't start with opens such a wrapper, and the
/// wrapper must be closed by the answer's last line (a fence of the same character, at least
/// as long). Closed, the first and last lines are dropped, unless the selection holds a
/// fence, the wrapper names no text format, dropping them would leave fewer fence lines than
/// the selection has, and the first line names a language or what it holds has no fences
/// (then the answer is the selection's own block, perhaps with its language spelled
/// differently or the text around it removed, and the reading below applies).
/// Not closed by the last line, the answer is refused: as cut off when the wrapper never
/// closes, or as "went on" when it closed earlier and only text followed (a provider path that
/// sets no cut-off flag, such as the installed Codex, can return either). The one exception is
/// a first line with an info string that opens one of the selection's own code blocks and
/// names no text format: that is the selection's block with the text before it removed, and
/// the reading below applies. A bare first line is never that exception.
///
/// An answer that starts with the selection's own first line is the selection's own text;
/// when the selection is exactly one fenced block and the answer closes that block before its
/// last line with only text after it, it is refused as "went on".
///
/// Otherwise a wrapper is one fence line first and one last, beyond the fence lines the
/// selection itself has; only then is it dropped, so a selection that is a fenced block, or
/// starts with one, keeps its own fences. An answer is cut off when it ends inside a code
/// block (a fence that opens and never closes) and the selection doesn't.
#[cfg(feature = "agent_automation")]
fn rewrite_replacement_from_answer(selection: &str, answer: &str) -> Result<String, String> {
    let selection_fences = fence_lines(selection);
    let trimmed = answer.trim();
    let lines: Vec<&str> = trimmed.lines().collect();
    if let Some((first, wrapper)) = lines
        .first()
        .and_then(|line| fence_opener(line).map(|fence| (line.trim(), fence)))
    {
        let selection_first = selection.trim_start().lines().next().unwrap_or("").trim();
        if selection_first.eq_ignore_ascii_case(first) {
            // The answer starts as the selection does. When the selection is exactly one
            // fenced block, that block's closing line must end the answer too: text after it
            // is the model's own words (the same answer spelled ```` ```javascript ```` for a
            // ```` ```js ```` block is refused the same way below).
            if is_one_fenced_block(selection) && wrapper_closed_then_only_text(&lines, wrapper) {
                return Err(REWRITE_WENT_ON.to_string());
            }
        } else {
            let closed = lines.len() >= 2 && closes_fence(lines[lines.len() - 1], wrapper);
            // The first line opens one of the selection's own code blocks (the answer starts
            // there because the text before the block was removed): no wrapper to close. Only
            // a fence with an info string counts: a bare fence is the shape of the model's own
            // wrapper, so a bare first line always has to be closed by the last line.
            let opens_own_block = selection_fences > 0
                && fence_has_info(first)
                && !is_text_format_fence(first)
                && block_opening_lines(selection)
                    .iter()
                    .any(|line| line.eq_ignore_ascii_case(first));
            if !closed && !opens_own_block {
                return Err(if wrapper_closed_then_only_text(&lines, wrapper) {
                    REWRITE_WENT_ON.to_string()
                } else {
                    REWRITE_CUT_OFF.to_string()
                });
            }
            if closed {
                let replacement = lines[1..lines.len() - 1].join("\n");
                if ends_inside_code_block(&replacement) && !ends_inside_code_block(selection) {
                    return Err(REWRITE_CUT_OFF.to_string());
                }
                // The selection's own block (re-spelled, or with the text around it removed)
                // rather than a wrapper: the first line names a language, or it is bare and
                // what it holds has no fences (a bare wrapper around text that still holds
                // blocks, after one of the selection's blocks was removed, is a wrapper).
                let own_block = selection_fences > 0
                    && !is_text_format_fence(first)
                    && fence_lines(&replacement) < selection_fences
                    && (fence_has_info(first) || fence_lines(&replacement) == 0);
                if !own_block {
                    return Ok(replacement);
                }
            }
        }
    }
    let wrapped = lines.len() >= 2
        && lines[0].trim_start().starts_with("```")
        && lines[lines.len() - 1].trim() == "```"
        && fence_lines(trimmed) >= selection_fences + 2;
    let replacement = if wrapped {
        lines[1..lines.len() - 1].join("\n")
    } else {
        answer.to_string()
    };
    if ends_inside_code_block(&replacement) && !ends_inside_code_block(selection) {
        return Err(REWRITE_CUT_OFF.to_string());
    }
    Ok(replacement)
}

/// Whether a wrapper opened by `lines[0]` (as `wrapper`) closes before the last line with only
/// lines that aren't fences after it. That closing line can only be the answer's last fence
/// line; it counts when it closes the wrapper and the lines between leave no inner block open.
/// Inner blocks are read as the model writes them: a fence line opens one, and a fence of its
/// own character closes it, so an inner block's closing line is never taken for the wrapper's
/// (with a bare wrapper, a bare inner block's lines pair up the same way).
#[cfg(feature = "agent_automation")]
fn wrapper_closed_then_only_text(lines: &[&str], wrapper: (char, usize)) -> bool {
    let Some(at) = lines.iter().rposition(|line| fence_opener(line).is_some()) else {
        return false;
    };
    at >= 1
        && at + 1 < lines.len()
        && closes_fence(lines[at], wrapper)
        && !ends_inside_code_block(&lines[1..at].join("\n"))
}

/// The lines of `text` (trimmed) that open a fenced code block, as Markdown reads them: a
/// fence line outside a block opens one; the line that closes it is not an opener.
#[cfg(feature = "agent_automation")]
fn block_opening_lines(text: &str) -> Vec<&str> {
    let mut openers = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        match open {
            None => {
                open = fence_opener(line);
                if open.is_some() {
                    openers.push(line.trim());
                }
            }
            Some(fence) => {
                if closes_fence(line, fence) {
                    open = None;
                }
            }
        }
    }
    openers
}

/// Whether `text` ends inside a fenced code block, as Markdown reads it: a fence line opens
/// a block, and only a line of that fence's character alone, at least as long, closes it (a
/// fence with a language after it, inside a block, is just text of that block).
#[cfg(feature = "agent_automation")]
fn ends_inside_code_block(text: &str) -> bool {
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        match open {
            None => open = fence_opener(line),
            Some(fence) => {
                if closes_fence(line, fence) {
                    open = None;
                }
            }
        }
    }
    open.is_some()
}

/// Rewrite a free-text selection with the configured provider and RETURN the rewrite (no write).
/// The whole source file is freshly read and hard-gated first, capped at 60 KiB, and the supplied
/// selection must occur exactly once. This keeps the later local splice unambiguous; the provider
/// still receives only the selected bytes and the plain-language intent.
#[cfg(feature = "agent_automation")]
pub(crate) fn ai_rewrite_text_with_config(
    snippet: &str,
    origin_path: &str,
    instruction: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<AiSelectionRewrite, String> {
    let p = Path::new(origin_path);
    if let Some(reason) = sensitive_path_reason(p) {
        return Err(format!("Not sent: {reason} Nothing left your machine."));
    }
    if snippet.trim().is_empty() {
        return Err("Not sent: no text was selected. Nothing left your machine.".to_string());
    }
    if snippet.contains('\0') {
        return Err("Not sent: the selection is not text. Nothing left your machine.".to_string());
    }
    if !p.is_file() {
        return Err("Not sent: that file no longer exists. Nothing left your machine.".to_string());
    }
    let file_len = p
        .metadata()
        .map(|metadata| metadata.len())
        .unwrap_or(u64::MAX);
    if file_len > READ_CAP {
        return Err(format!(
            "Not sent: this file is larger than {} KB. A safe exact replacement requires one complete fresh read, so nothing left your machine.",
            READ_CAP / 1024
        ));
    }
    let (blocked, source) = gate_file_content(p)?;
    if !blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            blocked.join(" ")
        ));
    }
    // The selection's line breaks may be `\r\n` in the file (FN-6).
    let matches = line_break_tolerant_matches(&source, snippet);
    let Some(&(start, end)) = matches.first() else {
        return Err("Not sent: the selected text is no longer present in the file. Reload it and select again.".to_string());
    };
    if matches.len() > 1 {
        return Err("Not sent: that text appears more than once. Select a slightly larger unique passage so Code Hangar cannot change the wrong place.".to_string());
    }
    let original = source[start..end].to_string();
    let secrets = secret_reasons(snippet);
    if !secrets.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            secrets.join(" ")
        ));
    }
    let language = language_of(p);
    let instruction = instruction.trim();
    if instruction.is_empty() {
        return Err("Describe in plain language what should change in the selection.".to_string());
    }
    if instruction.chars().count() > 1000 {
        return Err("Keep the requested change under 1,000 characters.".to_string());
    }
    let user = format!("Change only this selected {language} passage according to this intent: {instruction}\n\nOutput only the replacement for the selection:\n\n```\n{snippet}\n```");
    let system = rewrite_system_prompt(level);
    let max_tokens = rewrite_output_allowance(snippet);
    let remote_source =
        RemoteContentSource::path("selected passage from inventoried local file", origin_path);
    let rewritten = after_native_content_confirmation(
        config,
        &system,
        &user,
        max_tokens,
        &remote_source,
        || {
            let answer = hangar_ai::explain(config, &system, &user, max_tokens)?;
            // An answer cut at its allowance would replace the whole selection with
            // a part of it (FN-3).
            if hangar_ai::answer_was_cut_off() {
                return Err(REWRITE_CUT_OFF.to_string());
            }
            Ok(answer)
        },
    )?;
    let replacement = rewrite_replacement_from_answer(snippet, &rewritten)?;
    if replacement.len() > READ_CAP as usize || replacement.contains('\0') {
        return Err("The proposed replacement is not safe to stage because it is too large or is not plain text.".to_string());
    }
    let default_ending = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let replacement = replacement_with_file_endings(&original, &replacement, default_ending);
    Ok(AiSelectionRewrite {
        source,
        original,
        replacement,
        language,
    })
}

/// Reachability check for a provider draft — sends a fixed "ping" and no file/user content.
/// Every destination, including loopback, requires exact native consent: unlike normal use of a
/// saved local provider, this command accepts draft fields from the renderer.
pub(crate) fn ai_provider_test_with_config(
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let source = RemoteContentSource::label("fixed provider reachability test; no project content");
    after_native_content_confirmation_including_loopback(
        config,
        "Reply with the single word OK.",
        "ping",
        16,
        &source,
        || hangar_ai::provider_test(config),
    )
}

/// Best-effort token estimate (~4 chars/token), provider-agnostic and local (no network call), so
/// the UI can show an approximate input size before sending. Matches the explain preview's hint.
pub(crate) fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

fn summary_context_blocked(context: &str) -> Vec<String> {
    if context.trim().is_empty() {
        return vec!["This project has no README, manifest or text to summarize.".to_string()];
    }
    if context.contains('\0') {
        return vec!["The assembled project context is not text.".to_string()];
    }
    secret_reasons(context)
}

pub(crate) fn ai_summarize_project_preview(context: &str, level: &str) -> AiExplainPreview {
    let blocked = summary_context_blocked(context);
    let system = summary_system_prompt(level);
    let user = format!("Summarize this project from its local context:\n\n{context}");
    let send_chars = if blocked.is_empty() {
        system.chars().count().saturating_add(user.chars().count())
    } else {
        0
    };
    AiExplainPreview {
        blocked,
        send_chars,
        est_tokens: estimate_tokens(&system)
            .saturating_add(estimate_tokens(&user))
            .saturating_add(8),
        language: "Project context".to_string(),
    }
}

pub(crate) fn ai_summarize_project_disclosure_with_config(
    context: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<AiSendDisclosure, String> {
    let blocked = summary_context_blocked(context);
    if !blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            blocked.join(" ")
        ));
    }
    let system = summary_system_prompt(level);
    let user = format!("Summarize this project from its local context:\n\n{context}");
    let disclosure = hangar_ai::complete_request_disclosure(config, &system, &user, MAX_TOKENS)?;
    let send_chars = disclosure.request_body.chars().count() as u64;
    Ok(AiSendDisclosure {
        method: disclosure.method,
        url: disclosure.url,
        request_body: disclosure.request_body,
        fallback_request_body: disclosure.fallback_request_body,
        transport: disclosure.transport,
        mode: if config.format == hangar_ai::ProviderFormat::CodexOauth {
            "codex"
        } else if config.local {
            "local"
        } else {
            "api"
        }
        .to_string(),
        model: config.model.clone(),
        format: config.format.as_tag().to_string(),
        send_chars,
        est_tokens: send_chars.div_ceil(4),
    })
}

fn summary_system_prompt(level: &str) -> String {
    let base = "You are summarizing a local software project for the person who built it — possibly with AI tools and without deep programming knowledge. From the provided README excerpt, detected stack, run commands and file list, write a short, plain-language summary covering: what the project is and does, its tech stack, and how to run it when that is clear. Be concrete, neutral and honest: no praise, no enthusiasm, no filler, no exclamation marks — do not editorialize about whether the project is good or exciting. Never invent features, files, or instructions you cannot see in the provided context.";
    match level {
        "engineer" => format!("{base} The reader is comfortable with software concepts; be precise and concise (4-6 sentences)."),
        _ => format!("{base} The reader is a beginner; keep it simple and concrete (3-5 short sentences)."),
    }
}

/// Summarize a project from its already-assembled local context (README excerpt / manifests / file
/// list). Re-runs the secret scan on the EXACT text that will be sent and refuses if a secret is
/// found — defense in depth on top of the sensitive-path guard the caller already applied when it
/// read those files. The provider (local loopback or external API) is resolved by the caller.
pub(crate) fn ai_summarize_project_with_config(
    context: &str,
    level: &str,
    config: &hangar_ai::ProviderConfig,
) -> Result<String, String> {
    let blocked = summary_context_blocked(context);
    if !blocked.is_empty() {
        return Err(format!(
            "Not sent: {} Nothing left your machine.",
            blocked.join(" ")
        ));
    }
    let user = format!("Summarize this project from its local context:\n\n{context}");
    let system = summary_system_prompt(level);
    let source = RemoteContentSource::label("backend-assembled, secret-gated project context");
    after_native_content_confirmation(config, &system, &user, MAX_TOKENS, &source, || {
        hangar_ai::explain(config, &system, &user, MAX_TOKENS)
    })
}

/// Max characters of any single curated-context excerpt folded into a project summary. Small on
/// purpose: the excerpt is a hint about the file, not its full contents, and keeps total prompt
/// size (and cost) modest across several context files.
#[cfg(feature = "agent_automation")]
const CONTEXT_EXCERPT_MAX_CHARS: usize = 800;

/// Produce a bounded, send-SAFE excerpt of a curated context file, or `None` if it must not be sent.
///
/// This is the SAME send-gate the file explain/summary use, applied to each curated context file
/// before ANY of its bytes go into the AI-summary prompt: the sensitive/Protected-Zone path gate
/// runs first, then the single read whose scanned bytes ARE the candidate bytes (binary refused,
/// `secret_reasons` refused). Only a fully-clean file yields text, and only its first
/// `CONTEXT_EXCERPT_MAX_CHARS` characters. The whole assembled prompt is re-scanned by
/// `ai_summarize_project_with_config` before it leaves the machine, so this is defense in depth, not
/// the sole barrier. Best-effort: a missing/gated/secret-bearing file simply contributes no excerpt
/// (its name is still safe to list), never an error.
#[cfg(feature = "agent_automation")]
pub(crate) fn gated_context_excerpt(path: &str) -> Option<String> {
    let p = Path::new(path);
    if sensitive_path_reason(p).is_some() || !p.is_file() {
        return None;
    }
    let (blocked, content) = gate_file_content(p).ok()?;
    if !blocked.is_empty() {
        return None;
    }
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut excerpt: String = trimmed.chars().take(CONTEXT_EXCERPT_MAX_CHARS).collect();
    if trimmed.chars().count() > CONTEXT_EXCERPT_MAX_CHARS {
        excerpt.push('…');
    }
    Some(excerpt)
}

/// Best-effort model list for a configured provider (empty unless it's an OpenAI-compatible
/// endpoint exposing `/models`). Drives an optional dropdown; the UI falls back to free text.
pub(crate) fn ai_provider_models_with_config(
    config: &hangar_ai::ProviderConfig,
) -> Result<Vec<String>, String> {
    hangar_ai::provider_models(config)
}

/// Remove General AI's saved key (for whichever service it was saved). Saving and status live in
/// `lib.rs`, next to the settings the key is tied to.
pub fn ai_key_clear() -> Result<(), String> {
    hangar_ai::key_clear()
}

pub fn ai_key_clear_fingerprints() -> Vec<Option<String>> {
    hangar_ai::key_clear_fingerprints()
}

pub fn ai_key_clear_exact(expected: &[Option<String>]) -> Result<(), String> {
    hangar_ai::key_clear_exact(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CV-3: a selection that is, starts with or holds a fenced code block keeps its
    /// own fences; only the model's wrapper is dropped, and only an opening fence that
    /// never closes counts as a cut-off answer.
    #[cfg(feature = "agent_automation")]
    #[test]
    fn a_rewrite_of_fenced_code_is_not_called_cut_off() {
        let block = "```bash\nnpm ci\n```";
        // The selection is one fenced block: wrapped or not, its fences stay.
        assert_eq!(
            rewrite_replacement_from_answer(block, "```markdown\n```bash\nnpm i\n```\n```")
                .unwrap(),
            "```bash\nnpm i\n```"
        );
        assert_eq!(
            rewrite_replacement_from_answer(block, "```bash\nnpm i\n```").unwrap(),
            "```bash\nnpm i\n```"
        );
        // It starts with a block and goes on in prose.
        let starts = "```js\nlet a = 1;\n```\nThen run it.";
        assert_eq!(
            rewrite_replacement_from_answer(
                starts,
                "```markdown\n```js\nconst a = 1;\n```\nThen run it once.\n```"
            )
            .unwrap(),
            "```js\nconst a = 1;\n```\nThen run it once."
        );
        // It holds a block in the middle.
        let holds = "Install:\n```\nnpm ci\n```\nDone.";
        assert_eq!(
            rewrite_replacement_from_answer(holds, "Install it:\n```\nnpm i\n```\nDone.").unwrap(),
            "Install it:\n```\nnpm i\n```\nDone."
        );
        // Plain prose wrapped in a fence loses the wrapper, as before.
        assert_eq!(
            rewrite_replacement_from_answer("Hello there", "```\nHello, there\n```").unwrap(),
            "Hello, there"
        );
        // A fence that opens and never closes is a cut-off answer.
        for (selection, answer) in [
            ("Hello there", "```\nHello, th"),
            (block, "```markdown\n```bash\nnpm"),
            (holds, "Install it:\n```\nnpm i"),
        ] {
            assert_eq!(
                rewrite_replacement_from_answer(selection, answer).unwrap_err(),
                REWRITE_CUT_OFF
            );
        }
    }

    /// DV-6 (and FN-3's Codex path): an answer that opens with a ```` ```markdown ````
    /// wrapper the selection doesn't start with must close it. Cut off in the prose after
    /// an inner block, or missing only the wrapper's closing fence, it is refused, never
    /// staged with the wrapper line kept and the selection's tail lost.
    #[cfg(feature = "agent_automation")]
    #[test]
    fn a_wrapped_answer_cut_off_after_an_inner_block_is_refused() {
        let starts = "```js\nlet a = 1;\n```\nThen run it. More words follow here.";
        for answer in [
            // Cut in the prose after the inner block (the verify report's case).
            "```markdown\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            // Everything but the wrapper's closing fence.
            "```markdown\n```js\nconst a = 1;\n```\nThen run it once. More words follow.",
            // Cut right after the inner block's closing fence.
            "```markdown\n```js\nconst a = 1;\n```",
            "```md\n```js\nconst a = 1;\n```\nThen",
            "```Text\nThen run it once",
        ] {
            assert_eq!(
                rewrite_replacement_from_answer(starts, answer).unwrap_err(),
                REWRITE_CUT_OFF,
                "{answer}"
            );
        }
        let holds = "Install:\n```\nnpm ci\n```\nDone.";
        assert_eq!(
            rewrite_replacement_from_answer(
                holds,
                "```markdown\nInstall it:\n```\nnpm i\n```\nDone."
            )
            .unwrap_err(),
            REWRITE_CUT_OFF
        );
        // Closed wrappers are dropped, as before.
        assert_eq!(
            rewrite_replacement_from_answer(
                starts,
                "```markdown\n```js\nconst a = 1;\n```\nThen run it once.\n```"
            )
            .unwrap(),
            "```js\nconst a = 1;\n```\nThen run it once."
        );
        assert_eq!(
            rewrite_replacement_from_answer("Hello there", "```text\nHello, there\n```").unwrap(),
            "Hello, there"
        );
        // A selection that itself starts with that fence keeps its own reading.
        let own = "```markdown\n# Title\n```";
        assert_eq!(
            rewrite_replacement_from_answer(own, "```markdown\n# New title\n```").unwrap(),
            "```markdown\n# New title\n```"
        );
        // A fence naming code wraps plain text the same way.
        assert_eq!(
            rewrite_replacement_from_answer("let a = 1;", "```js\nconst a = 1;\n```").unwrap(),
            "const a = 1;"
        );

        // Any wrapper shape the selection doesn't start with must close (DV-6 follow-up):
        // four backticks (the CommonMark way to wrap Markdown that holds fences), tildes,
        // a bare fence, and a code fence around prose.
        for answer in [
            "````markdown\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            "````\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            "~~~markdown\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            "~~~\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            "```\n```js\nconst a = 1;\n```\nThen run it once. Mo",
            // A four-backtick wrapper is not closed by three.
            "````markdown\n```js\nconst a = 1;\n```\nThen run it once.\n```",
            // Tildes are not closed by backticks.
            "~~~\n```js\nconst a = 1;\n```\nThen run it once.\n```",
        ] {
            assert_eq!(
                rewrite_replacement_from_answer(starts, answer).unwrap_err(),
                REWRITE_CUT_OFF,
                "{answer}"
            );
        }
        for (answer, fences) in [
            (
                "````markdown\n```js\nconst a = 1;\n```\nThen run it once.\n````",
                "````",
            ),
            (
                "~~~markdown\n```js\nconst a = 1;\n```\nThen run it once.\n~~~",
                "~~~",
            ),
            (
                "```\n```js\nconst a = 1;\n```\nThen run it once.\n```",
                "```",
            ),
        ] {
            assert_eq!(
                rewrite_replacement_from_answer(starts, answer).unwrap(),
                "```js\nconst a = 1;\n```\nThen run it once.",
                "{fences}"
            );
        }
        assert_eq!(
            rewrite_replacement_from_answer("Hello there", "~~~\nHello, there\n~~~").unwrap(),
            "Hello, there"
        );
        assert_eq!(
            rewrite_replacement_from_answer("Hello there", "~~~text\nHello, th").unwrap_err(),
            REWRITE_CUT_OFF
        );
        // The selection's own block with its language spelled differently keeps its fences.
        assert_eq!(
            rewrite_replacement_from_answer(
                "```js\nlet a = 1;\n```",
                "```javascript\nconst a = 1;\n```"
            )
            .unwrap(),
            "```javascript\nconst a = 1;\n```"
        );
        assert_eq!(
            rewrite_replacement_from_answer("```js\nlet a = 1;\n```", "```javascript\nconst a")
                .unwrap_err(),
            REWRITE_CUT_OFF
        );

        // A selection that holds (but doesn't start with) a fenced block keeps that block's
        // fences when the answer is only the block (the text before it was removed).
        let intro = "Run this:\n```sh\nnpm ci\n```";
        assert_eq!(
            rewrite_replacement_from_answer(intro, "```sh\nnpm i\n```").unwrap(),
            "```sh\nnpm i\n```"
        );
        assert_eq!(
            rewrite_replacement_from_answer(intro, "```bash\nnpm i\n```").unwrap(),
            "```bash\nnpm i\n```"
        );
        // Intro removed, the text after the block kept: the answer is read whole, not as a
        // wrapper that went on.
        let around = "Intro\n```sh\nnpm ci\n```\nOutro";
        assert_eq!(
            rewrite_replacement_from_answer(around, "```sh\nnpm i\n```\nOutro").unwrap(),
            "```sh\nnpm i\n```\nOutro"
        );
        assert_eq!(
            rewrite_replacement_from_answer(around, "```sh\nnpm i\n```").unwrap(),
            "```sh\nnpm i\n```"
        );
        // Still cut off when it ends inside that block.
        assert_eq!(
            rewrite_replacement_from_answer(around, "```sh\nnpm i").unwrap_err(),
            REWRITE_CUT_OFF
        );
        // A bare fence that only closes the selection's block is not one of its openers, so
        // a bare wrapper still has to close.
        assert_eq!(
            rewrite_replacement_from_answer(around, "```\nIntro\n```sh\nnpm i\n```\nOutro")
                .unwrap_err(),
            REWRITE_CUT_OFF
        );
        // A text-format wrapper is always a wrapper.
        assert_eq!(
            rewrite_replacement_from_answer(
                around,
                "```markdown\nIntro\n```sh\nnpm i\n```\nOutro\n```"
            )
            .unwrap(),
            "Intro\n```sh\nnpm i\n```\nOutro"
        );

        // A selection that holds a bare block: a bare first line is never taken for that
        // block, so a bare wrapper still has to close (fix round 2).
        let holds = "Install:\n```\nnpm ci\n```\nDone.";
        // Cut off after an inner tagged block: refused, the selection's tail is not lost.
        assert_eq!(
            rewrite_replacement_from_answer(holds, "```\nInstall it:\n```bash\nnpm i\n```\nDo")
                .unwrap_err(),
            REWRITE_CUT_OFF
        );
        // Only the block, bare and closed: it holds no fences, so it is the selection's own
        // block and keeps its fences.
        assert_eq!(
            rewrite_replacement_from_answer(holds, "```\nnpm i\n```").unwrap(),
            "```\nnpm i\n```"
        );
        // The block with text after it can't be told from a wrapper with words after it:
        // refused, never staged.
        assert_eq!(
            rewrite_replacement_from_answer(holds, "```\nnpm i\n```\nDone.").unwrap_err(),
            REWRITE_WENT_ON
        );
        // One of two bare blocks removed on request, the answer in a closed bare wrapper:
        // what it holds still has fences, so it is a wrapper and is dropped.
        let two = "Intro\n```\na\n```\nmid\n```\nb\n```\nOutro";
        assert_eq!(
            rewrite_replacement_from_answer(two, "```\nIntro\n```\na\n```\nOutro\n```").unwrap(),
            "Intro\n```\na\n```\nOutro"
        );
    }

    /// A closed wrapper followed by a line of the model's own words is not "cut off": it is
    /// refused because the answer went on after its end, and nothing of it is staged.
    #[cfg(feature = "agent_automation")]
    #[test]
    fn a_closed_wrapper_followed_by_chatter_is_refused_with_its_own_reason() {
        let starts = "```js\nlet a = 1;\n```\nThen run it. More words follow here.";
        for (selection, answer) in [
            (
                starts,
                "```markdown\n```js\nconst a = 1;\n```\nThen run it once.\n```\nI tightened the wording.",
            ),
            (
                starts,
                "````markdown\n```js\nconst a = 1;\n```\nThen run it once.\n````\nI tightened it.\nHope that helps.",
            ),
            ("Hello there", "```text\nHello, there\n```\nI added a comma."),
            ("Hello there", "~~~\nHello, there\n~~~\nI added a comma."),
            ("let a = 1;", "```js\nconst a = 1;\n```\nI changed let to const."),
            (
                "```js\nlet a = 1;\n```",
                "```javascript\nconst a = 1;\n```\nI changed let to const.",
            ),
            // The same answer spelled as the selection is refused the same way.
            (
                "```js\nlet a = 1;\n```",
                "```js\nconst a = 1;\n```\nI changed let to const.",
            ),
            // A closed bare wrapper around a selection that holds a bare block, then words:
            // the wrapper line and the words never reach the file (fix round 2).
            (
                "Install:\n```\nnpm ci\n```\nDone.",
                "```\nInstall it:\n```\nnpm i\n```\nDone.\n```\nI changed the wording.",
            ),
        ] {
            assert_eq!(
                rewrite_replacement_from_answer(selection, answer).unwrap_err(),
                REWRITE_WENT_ON,
                "{answer}"
            );
        }
        // More fences after the wrapper's first close: the answer was cut off, not chatter.
        let holds = "Install:\n```\nnpm ci\n```\nDone.";
        assert_eq!(
            rewrite_replacement_from_answer(
                holds,
                "```markdown\nInstall it:\n```\nnpm i\n```\nDone."
            )
            .unwrap_err(),
            REWRITE_CUT_OFF
        );
        assert!(!REWRITE_WENT_ON.contains('!'));
    }

    /// FN-6 / RT-1: a multi-line selection from a text box (`\n`) is found in a
    /// CRLF file, and the replacement takes the file's endings, so the file
    /// stays CRLF; in a mixed file each replaced line takes the ending of the
    /// selected line in its place.
    #[test]
    fn a_rewrite_keeps_the_files_line_endings() {
        let source = "a\r\nb\r\nc\r\n";
        let spans = line_break_tolerant_matches(source, "a\nb");
        assert_eq!(spans, vec![(0, 4)]);
        let original = &source[spans[0].0..spans[0].1];
        assert_eq!(original, "a\r\nb");
        let replacement = replacement_with_file_endings(original, "A\nB", "\r\n");
        let candidate = format!(
            "{}{replacement}{}",
            &source[..spans[0].0],
            &source[spans[0].1..]
        );
        assert_eq!(candidate.as_bytes(), b"A\r\nB\r\nc\r\n");
        // More lines than were selected: the extra break takes the last one's.
        assert_eq!(
            replacement_with_file_endings("a\r\nb", "A\nB\nC", "\n"),
            "A\r\nB\r\nC"
        );
        // A one-line selection grown to two lines takes the file's usual ending.
        assert_eq!(replacement_with_file_endings("a", "A\nB", "\r\n"), "A\r\nB");
        // Mixed file: each break keeps its own.
        let mixed = "one\ntwo\r\nthree\n";
        let spans = line_break_tolerant_matches(mixed, "one\ntwo\nthree");
        assert_eq!(spans.len(), 1);
        let original = &mixed[spans[0].0..spans[0].1];
        assert_eq!(
            replacement_with_file_endings(original, "ONE\nTWO\nTHREE", "\n"),
            "ONE\nTWO\r\nTHREE"
        );
        // An exact LF file is untouched; two matches are two.
        assert_eq!(line_break_tolerant_matches("x\ny\nx\ny", "x\ny").len(), 2);
        assert!(line_break_tolerant_matches("a\r\nb", "a\nc").is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn send_question_names_what_where_and_size_without_hashes_and_escapes_paths() {
        let summary = RemoteContentSend {
            destination: "https://api.example.test/v1/chat/completions".into(),
            transport: "Complete response; no automatic retry.".into(),
            body_bytes: 4_300,
            body_blake3: "b".repeat(64),
            fallback_body: Some((2_048, "c".repeat(64))),
            codex_executable: None,
            source: RemoteContentSource::path(
                "inventoried local file",
                "C:\\synthetic\\project\\main\n\u{202E}.rs",
            ),
            source_blake3: "d".repeat(64),
        };
        let message = remote_content_send_message(&summary);
        assert!(message.contains("What: This file"));
        assert!(message.contains("Size: 4.2 KB"));
        assert!(message.contains("Sent to: https://api.example.test/v1/chat/completions"));
        assert!(message.contains("It goes over the internet."));
        assert!(message.contains("sends the same text once more (2.0 KB)"));
        assert!(message.contains("\\u{000a}"), "{message}");
        assert!(!message.contains('\u{202E}'));
        for hidden in ["b".repeat(64), "c".repeat(64), "d".repeat(64)] {
            assert!(!message.contains(&hidden));
        }

        let local = RemoteContentSend {
            destination: "http://127.0.0.1:11434/v1/chat/completions".into(),
            fallback_body: None,
            ..summary
        };
        let message = remote_content_send_message(&local);
        assert!(message.contains("stays on this PC"));
        assert!(!message.contains("over the internet"));
        // Caused by an AI app: the question names it.
        let _ai = hangar_core::AiCausedQuestions::begin_for_app("Cursor");
        let message = remote_content_send_message(&local);
        assert!(
            message.contains("Cursor (an AI app connected to Code Hangar) asked for this"),
            "{message}"
        );
        assert!(!message.contains("just asked for this in Code Hangar"));
    }

    #[test]
    fn remote_content_confirmation_is_bound_to_backend_body_and_denial_sends_nothing() {
        use std::cell::Cell;

        let config = hangar_ai::ProviderConfig {
            base_url: "https://api.example.test/v1".into(),
            model: "example-model".into(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: false,
        };
        let system = "Explain the selected text.";
        let user = "local project content";
        let source = RemoteContentSource::path(
            "inventoried local file",
            r"C:\synthetic\project\src\main.rs",
        );
        let disclosure = hangar_ai::complete_request_disclosure(&config, system, user, 37).unwrap();
        let sends = Cell::new(0);
        let declined: Result<&str, String> = with_content_confirmation(
            &config,
            system,
            user,
            37,
            &source,
            |summary| {
                assert_eq!(summary.destination, disclosure.url);
                assert_eq!(summary.body_bytes, disclosure.request_body.len());
                assert_eq!(
                    summary.body_blake3,
                    blake3::hash(disclosure.request_body.as_bytes())
                        .to_hex()
                        .to_string()
                );
                assert_eq!(summary.fallback_body, None);
                assert!(!summary.transport.is_empty());
                assert_eq!(summary.source, source);
                assert_eq!(
                    summary.source_blake3,
                    blake3::hash(serde_json::to_vec(&source).unwrap().as_slice())
                        .to_hex()
                        .to_string()
                );
                Ok(false)
            },
            || {
                sends.set(sends.get() + 1);
                Ok("sent")
            },
        );
        assert!(declined.unwrap_err().contains("Not sent"));
        assert_eq!(sends.get(), 0);

        let approved = with_content_confirmation(
            &config,
            system,
            user,
            37,
            &source,
            |_| Ok(true),
            || {
                sends.set(sends.get() + 1);
                Ok("authorized result")
            },
        )
        .unwrap();
        assert_eq!(approved, "authorized result");
        assert_eq!(sends.get(), 1);
    }

    #[test]
    fn loopback_content_send_never_opens_remote_confirmation() {
        use std::cell::Cell;

        for local in [true, false] {
            let config = hangar_ai::ProviderConfig {
                base_url: "http://127.0.0.1:11434/v1".into(),
                model: "local-model".into(),
                format: hangar_ai::ProviderFormat::ChatCompletions,
                local,
            };
            let confirmed = Cell::new(false);
            let source = RemoteContentSource::label("selected local text");
            let sent = with_content_confirmation(
                &config,
                "system",
                "selected local text",
                12,
                &source,
                |_| {
                    confirmed.set(true);
                    Ok(false)
                },
                || Ok("local result"),
            )
            .unwrap();
            assert_eq!(sent, "local result");
            assert!(!confirmed.get());
        }
    }

    #[test]
    fn loopback_draft_test_requires_exact_confirmation_and_denial_sends_nothing() {
        use std::cell::Cell;

        let config = hangar_ai::ProviderConfig {
            base_url: "http://127.0.0.1:54321/v1".into(),
            model: "local-model".into(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        let source = RemoteContentSource::label("fixed provider reachability test");
        let confirmations = Cell::new(0);
        let sends = Cell::new(0);
        let result: Result<(), String> = with_content_confirmation_including_loopback(
            &config,
            "Reply with the single word OK.",
            "ping",
            16,
            &source,
            |summary| {
                confirmations.set(confirmations.get() + 1);
                assert_eq!(
                    summary.destination,
                    "http://127.0.0.1:54321/v1/chat/completions"
                );
                assert_eq!(summary.source, source);
                Ok(false)
            },
            || {
                sends.set(sends.get() + 1);
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("declined"));
        assert_eq!(confirmations.get(), 1);
        assert_eq!(sends.get(), 0);
    }

    #[test]
    fn invalid_local_destination_and_confirmation_failure_are_fail_closed() {
        use std::cell::Cell;

        let remote = hangar_ai::ProviderConfig {
            base_url: "https://api.example.test/v1".into(),
            model: "example-model".into(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: false,
        };
        let sends = Cell::new(0);
        let source = RemoteContentSource::label("synthetic test content");
        let failed: Result<(), String> = with_content_confirmation(
            &remote,
            "system",
            "user content",
            12,
            &source,
            |_| Err("Windows dialog unavailable".into()),
            || {
                sends.set(sends.get() + 1);
                Ok(())
            },
        );
        assert!(failed.unwrap_err().contains("unavailable"));
        assert_eq!(sends.get(), 0);

        let invalid_local = hangar_ai::ProviderConfig {
            local: true,
            ..remote
        };
        let failed: Result<(), String> = with_content_confirmation(
            &invalid_local,
            "system",
            "user content",
            12,
            &source,
            |_| Ok(true),
            || {
                sends.set(sends.get() + 1);
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(sends.get(), 0);
    }

    fn recorded_change_set(content: &str) -> SessionChangeSet {
        serde_json::from_value(serde_json::json!({
            "path": "project:1",
            "sourceKind": "Combined local evidence",
            "coverage": {
                "level": "full",
                "label": "Fused local evidence",
                "note": "Observed from local records only."
            },
            "files": [{
                "path": "src/app.ts",
                "edits": [{
                    "source": "Cursor edit_file_v2",
                    "summary": "Recorded Cursor file edit",
                    "provenance": "Recorded Cursor diff bubble",
                    "confidence": "observed",
                    "reality": {
                        "status": "applied",
                        "label": "Appears applied",
                        "note": "The recorded after-block was found.",
                        "observedMs": 1700000000000i64
                    },
                    "request": "Change the label",
                    "hunks": [{
                        "header": "Recorded Cursor edit",
                        "oldStart": 1,
                        "newStart": 1,
                        "lines": [
                            { "kind": "removed", "content": "old", "oldLine": 1 },
                            { "kind": "added", "content": content, "newLine": 1 }
                        ]
                    }],
                    "addedLines": 1,
                    "removedLines": 1
                }],
                "addedLines": 1,
                "removedLines": 1,
                "reality": {
                    "status": "applied",
                    "label": "Appears applied",
                    "note": "The recorded after-block was found.",
                    "observedMs": 1700000000000i64
                }
            }],
            "editCount": 1,
            "addedLines": 1,
            "removedLines": 1,
            "redactedCount": 0,
            "parsedRecords": 1,
            "omittedRecords": 0
        }))
        .unwrap()
    }

    #[test]
    fn blocks_sensitive_paths() {
        let p = ai_explain_preview_for_path("C:\\Users\\me\\.ssh\\id_rsa").unwrap();
        assert!(!p.blocked.is_empty());
        let p2 = ai_explain_preview_for_path("project\\.env").unwrap();
        assert!(!p2.blocked.is_empty());
        let p3 = ai_explain_preview_for_path("project\\server.pem").unwrap();
        assert!(!p3.blocked.is_empty());
    }

    /// The send gate is never weaker than the local rules: every credential
    /// file the reader hides (CH-P2-08) is refused by its name alone,
    /// including names the gate's own list does not spell out (`id_ecdsa`,
    /// `id_rsa_github`, `.envrc`, `_netrc`, `pgpass.conf`, `production.env`).
    /// The text is plain, so only the name can refuse it: the same text under
    /// an ordinary name would be sent.
    #[test]
    fn refuses_every_credential_file_the_local_rules_hide() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let text = "Plain synthetic notes for a test.\n";
        for name in [
            ".env.local",
            ".env-production",
            ".envrc",
            ".npmrc",
            ".pypirc",
            "_netrc",
            "pgpass.conf",
            "id_ecdsa",
            "id_rsa_github",
            "id_ed25519_sk",
            "production.env",
            "app.dev.env",
        ] {
            let path = docs.join(name);
            std::fs::write(&path, text).unwrap();
            let path = path.to_string_lossy().to_string();
            assert!(hangar_protect::is_sensitive_path(&path), "{name}");
            let preview = ai_explain_preview_for_path(&path).unwrap();
            assert_eq!(preview.send_chars, 0, "{name} must never be sent");
            assert!(
                preview
                    .blocked
                    .iter()
                    .any(|reason| reason.contains("never sent")),
                "{name}: {:?}",
                preview.blocked
            );
        }
        let ordinary = docs.join("notes.txt");
        std::fs::write(&ordinary, text).unwrap();
        let preview = ai_explain_preview_for_path(&ordinary.to_string_lossy()).unwrap();
        assert!(preview.blocked.is_empty(), "{:?}", preview.blocked);
        assert!(preview.send_chars > 0);
    }

    #[test]
    fn project_summary_blocks_a_secret_and_empty_context() {
        let config = hangar_ai::ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: "test".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        // A secret in the assembled context blocks the summary BEFORE any network call — the same
        // send-gate that protects file explains protects the summary. A keyword-assignment form
        // (realistic for a README/manifest excerpt) and a known-prefix token both trip it.
        let leaky = "Title: My App\n\napi_key = abcdef0123456789abcdef0123456789abcdef01";
        let err = ai_summarize_project_with_config(leaky, "vibe", &config).unwrap_err();
        assert!(err.contains("Not sent"), "{err}");
        let prefixed = "Title: App\n\nDeploy with AKIAIOSFODNN7EXAMPLE today";
        assert!(ai_summarize_project_with_config(prefixed, "vibe", &config).is_err());
        // Empty context is refused too — nothing to summarize, no network call.
        assert!(ai_summarize_project_with_config("   ", "vibe", &config).is_err());
        // estimate_tokens is a local ~chars/4 heuristic (no network).
        assert_eq!(estimate_tokens("abcdefgh"), 2);
    }

    #[test]
    fn project_summary_preview_matches_the_exact_send_and_blocks_before_send() {
        let context = "Title: Local App\nStack: Rust and React\nRun: cargo run";
        let preview = ai_summarize_project_preview(context, "vibe");
        let system = summary_system_prompt("vibe");
        let user = format!("Summarize this project from its local context:\n\n{context}");

        assert!(preview.blocked.is_empty());
        assert_eq!(
            preview.send_chars,
            system.chars().count() + user.chars().count()
        );
        assert_eq!(
            preview.est_tokens,
            estimate_tokens(&system) + estimate_tokens(&user) + 8
        );

        let leaky = ai_summarize_project_preview(
            "Title: App\napi_key = abcdef0123456789abcdef0123456789abcdef01",
            "vibe",
        );
        assert!(!leaky.blocked.is_empty());
        assert_eq!(leaky.send_chars, 0);
    }

    #[test]
    fn project_summary_disclosure_contains_the_literal_non_streaming_request() {
        let config = hangar_ai::ProviderConfig {
            base_url: "http://127.0.0.1:8080/v1".to_string(),
            model: "summary-model".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        let context = "Title: Local App\nStack: Rust and React\nRun: cargo run";
        let disclosure =
            ai_summarize_project_disclosure_with_config(context, "vibe", &config).unwrap();
        let body: serde_json::Value = serde_json::from_str(&disclosure.request_body).unwrap();

        assert_eq!(disclosure.url, "http://127.0.0.1:8080/v1/chat/completions");
        assert_eq!(body["stream"], false);
        assert_eq!(body["model"], "summary-model");
        assert!(body["messages"][1]["content"]
            .as_str()
            .unwrap()
            .ends_with(context));
        assert!(disclosure.fallback_request_body.is_none());

        let error = ai_summarize_project_disclosure_with_config(
            "api_key = abcdef0123456789abcdef0123456789abcdef01",
            "vibe",
            &config,
        )
        .unwrap_err();
        assert!(error.contains("Not sent"), "{error}");
    }

    #[test]
    fn rewrite_output_budget_is_bounded_and_scales_with_the_selection() {
        assert_eq!(rewrite_output_allowance(""), REWRITE_MIN_TOKENS);
        assert_eq!(rewrite_output_allowance("short"), 260);
        // 4,000 ASCII chars: max(2,000 by bytes, 2,000 by chars) + 256.
        assert_eq!(rewrite_output_allowance(&"x".repeat(4_000)), 2_256);
        // 1,000 Japanese chars (3 bytes each): 1,500 by bytes + 256.
        assert_eq!(rewrite_output_allowance(&"\u{65e5}".repeat(1_000)), 1_756);
        assert_eq!(
            rewrite_output_allowance(&"x".repeat(100_000)),
            REWRITE_MAX_TOKENS
        );
    }

    #[test]
    fn explain_text_blocks_secret_empty_and_sensitive_origin() {
        let config = hangar_ai::ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: "test".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        let ok_origin = "project/src/main.rs";
        // The same secret send-gate guards a free-text selection: a secret in the snippet is
        // refused BEFORE any network call, exactly like a file explain.
        let leaky = "let token = ghp_abcdefghijklmnopqrstuvwxyz0123456789;";
        let err = ai_explain_text_with_config(leaky, ok_origin, "vibe", &config).unwrap_err();
        assert!(err.contains("Not sent"), "{err}");
        // An empty selection is refused — nothing to explain, no network call.
        assert!(ai_explain_text_with_config("   ", ok_origin, "vibe", &config).is_err());
        // A NUL byte means the selection is not text — refused.
        assert!(ai_explain_text_with_config("fn main() {}\0", ok_origin, "vibe", &config).is_err());
        // Parity with file explain: a sensitive/protected ORIGIN refuses even an innocuous snippet,
        // so a transiently-revealed sensitive file's text can never be selected and sent.
        assert!(ai_explain_text_with_config(
            "fn main() {}",
            "C:\\Users\\me\\.ssh\\id_rsa",
            "vibe",
            &config
        )
        .is_err());
        assert!(ai_explain_text_with_config("x = 1", "project/.env", "vibe", &config).is_err());
    }

    #[test]
    fn review_lens_is_question_led_read_only_and_uses_the_same_send_gate() {
        let prompt = review_system_prompt("vibe");
        assert!(prompt.contains("be-careful"));
        assert!(prompt.contains("double-check"));
        assert!(prompt.contains("heads-up"));
        assert!(prompt.contains("Example:"));
        assert!(prompt.contains("Do not rewrite code"));
        assert!(prompt.contains("phrase every risk as a question"));

        let config = hangar_ai::ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: "test".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        let secret = "const token = ghp_abcdefghijklmnopqrstuvwxyz0123456789;";
        let error =
            ai_review_text_with_config(secret, "project/src/main.ts", "vibe", &config).unwrap_err();
        assert!(error.contains("Not sent"), "{error}");
        assert!(ai_review_text_with_config("x = 1", "project/.env", "vibe", &config).is_err());
    }

    /// "Exactly what is sent" must stay exactly what is sent. It reconstructs
    /// the prompt through the same builder the send uses, so adding context to
    /// the prompt cannot make the disclosure a lie — this pins that rather than
    /// trusting it, because a second prompt builder is the obvious next change.
    #[test]
    fn the_disclosure_shows_the_agent_file_context_that_is_actually_sent() {
        let dir = tempfile::tempdir().unwrap();
        let agents = dir.path().join(".claude").join("agents");
        std::fs::create_dir_all(&agents).unwrap();
        let path = agents.join("reviewer.md");
        std::fs::write(&path, "Review the change and report what you find.\n").unwrap();
        let config = hangar_ai::ProviderConfig {
            base_url: "http://127.0.0.1:11434/v1".to_string(),
            model: "small-local".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };

        let disclosure = ai_send_disclosure_for_path(
            &path.to_string_lossy(),
            None,
            AiReadLens::Explain,
            "vibe",
            &config,
        )
        .unwrap();
        assert!(
            disclosure.request_body.contains("subagent"),
            "the disclosure must show the context the model is given: {}",
            disclosure.request_body
        );
        assert!(disclosure
            .request_body
            .contains("Review the change and report what you find."));
    }

    #[test]
    fn exact_send_disclosure_uses_fresh_gated_bytes_and_never_exposes_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.rs");
        std::fs::write(&path, "fn answer() -> u8 { 42 }\n").unwrap();
        let config = hangar_ai::ProviderConfig {
            base_url: "http://127.0.0.1:11434/v1".to_string(),
            model: "small-local".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };

        let disclosure = ai_send_disclosure_for_path(
            &path.to_string_lossy(),
            None,
            AiReadLens::Explain,
            "vibe",
            &config,
        )
        .unwrap();
        assert_eq!(disclosure.method, "POST");
        assert_eq!(disclosure.url, "http://127.0.0.1:11434/v1/chat/completions");
        assert_eq!(disclosure.mode, "local");
        assert_eq!(disclosure.model, "small-local");
        assert!(disclosure.request_body.contains("fn answer() -> u8 { 42 }"));
        assert!(disclosure.request_body.contains("\"stream\":true"));
        assert!(disclosure
            .fallback_request_body
            .as_deref()
            .is_some_and(|body| body.contains("\"stream\":false")));
        for forbidden in ["authorization", "bearer", "api-key", "x-api-key"] {
            assert!(!disclosure
                .request_body
                .to_ascii_lowercase()
                .contains(forbidden));
        }

        std::fs::write(
            &path,
            "const token = \"ghp_abcdefghijklmnopqrstuvwxyz0123456789\";\n",
        )
        .unwrap();
        let error = ai_send_disclosure_for_path(
            &path.to_string_lossy(),
            None,
            AiReadLens::Explain,
            "vibe",
            &config,
        )
        .unwrap_err();
        assert!(error.contains("Not sent"), "{error}");
    }

    #[test]
    fn disclosure_and_streaming_helpers_remain_read_only() {
        let source = include_str!("ai_assist.rs");
        for (start, end, required) in [
            (
                "fn send_gated_prompt(",
                "fn stream_gated_prompt",
                "hangar_ai::explain",
            ),
            (
                "fn stream_gated_prompt",
                "/// Explain a file",
                "hangar_ai::explain_stream",
            ),
            (
                "pub(crate) fn ai_send_disclosure_for_path",
                "fn selected_change_context",
                "hangar_ai::request_disclosure",
            ),
        ] {
            let body = source
                .split_once(start)
                .and_then(|(_, rest)| rest.split_once(end).map(|(body, _)| body))
                .expect("AI read helper body");
            assert!(body.contains(required), "{start} does not call {required}");
            for forbidden in [
                "std::fs::write",
                "File::create",
                "write_file_content",
                "apply_value_edit",
                "hangar_mutation",
                "Command::new",
            ] {
                assert!(!body.contains(forbidden), "{start} contains {forbidden}");
            }
        }
    }

    #[test]
    fn every_provider_backed_ai_surface_remains_read_only() {
        let source = include_str!("ai_assist.rs");
        let marker = "pub(crate) fn ai_";
        let line_marker = "\npub(crate) fn ai_";
        let starts: Vec<usize> = source
            .match_indices(line_marker)
            .map(|(index, _)| index + 1)
            .collect();
        let mut checked = Vec::new();
        for (position, start) in starts.iter().copied().enumerate() {
            let mut end = starts.get(position + 1).copied().unwrap_or(source.len());
            let body_start = start + marker.len();
            for boundary in ["\nfn ", "\n#[cfg("] {
                if let Some(offset) = source[body_start..end].find(boundary) {
                    end = end.min(body_start + offset);
                }
            }
            let segment = &source[start..end];
            let name = format!(
                "ai_{}",
                segment[marker.len()..]
                    .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                    .next()
                    .unwrap_or_default()
            );
            let provider_backed = ["hangar_ai::", "send_gated_prompt(", "stream_gated_prompt("]
                .iter()
                .any(|needle| segment.contains(needle));
            if !provider_backed {
                continue;
            }
            checked.push(name.clone());
            for forbidden in [
                "std::fs::write",
                "fs::write",
                "File::create",
                "write_file_content",
                "write_file_with_snapshot",
                "apply_value_edit",
                "edit_snapshot_restore",
                "hangar_mutation",
                "Command::new",
            ] {
                assert!(!segment.contains(forbidden), "{name} contains {forbidden}");
            }
        }

        for required in [
            "ai_walkthrough_file_for_path",
            "ai_follow_up_for_path",
            "ai_explain_file_for_path",
            "ai_review_file_for_path",
            "ai_narrate_change_set",
            "ai_explain_recorded_change",
            "ai_review_change_set_with_config",
            "ai_rewrite_text_with_config",
            "ai_summarize_project_with_config",
        ] {
            assert!(
                checked.iter().any(|name| name == required),
                "did not audit {required}"
            );
        }
        assert!(checked.len() >= 15, "only audited {checked:?}");
    }

    #[test]
    fn change_ai_context_is_bounded_grounded_and_secret_gated() {
        let clean = recorded_change_set("new");
        let preview = ai_change_set_preview(&clean, None, None, None).unwrap();
        assert!(preview.blocked.is_empty());
        assert!(preview.send_chars > 0);
        assert_eq!(preview.language, "Recorded changes");
        let one = selected_change_context(&clean, None, Some("src\\app.ts"), Some(0)).unwrap();
        assert!(one.contains("Recorded Cursor diff bubble"));
        assert!(one.contains("observedMs"));
        assert!(selected_change_context(&clean, None, Some("src/missing.ts"), Some(0)).is_err());
        assert!(selected_change_context(&clean, None, Some("src/app.ts"), None).is_err());

        let leaky = recorded_change_set("ghp_abcdefghijklmnopqrstuvwxyz0123456789");
        let blocked = ai_change_set_preview(&leaky, None, None, None).unwrap();
        assert!(!blocked.blocked.is_empty());
        let config = hangar_ai::ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: "test".to_string(),
            format: hangar_ai::ProviderFormat::ChatCompletions,
            local: true,
        };
        let error = ai_narrate_change_set(&leaky, "vibe", &config).unwrap_err();
        assert!(error.contains("Not sent"), "{error}");
    }

    #[test]
    fn selected_change_context_never_folds_case_distinct_file_evidence() {
        let mut upper = recorded_change_set("UPPER_ONLY_EVIDENCE");
        upper.files[0].path = "README.md".to_string();
        let mut lower = recorded_change_set("lower_only_evidence");
        lower.files[0].path = "readme.md".to_string();
        upper.files.push(lower.files.remove(0));
        upper.edit_count = 2;
        upper.added_lines = 2;
        upper.removed_lines = 2;

        let selected = selected_change_context(&upper, None, Some("README.md"), Some(0)).unwrap();
        assert!(selected.contains("UPPER_ONLY_EVIDENCE"));
        assert!(!selected.contains("lower_only_evidence"));

        let selected_lower =
            selected_change_context(&upper, None, Some("readme.md"), Some(0)).unwrap();
        assert!(selected_lower.contains("lower_only_evidence"));
        assert!(!selected_lower.contains("UPPER_ONLY_EVIDENCE"));

        let mut ambiguous = upper.clone();
        ambiguous.files.push(ambiguous.files[0].clone());
        let error =
            selected_change_context(&ambiguous, None, Some("README.md"), Some(0)).unwrap_err();
        assert!(error.contains("ambiguous"), "{error}");
    }

    #[cfg(windows)]
    #[test]
    fn selected_change_context_preserves_a_proven_case_insensitive_ntfs_alias() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("ordinary-project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("README.md"), "same-native-file").unwrap();
        if !fs::read_to_string(project.join("readme.md"))
            .is_ok_and(|text| text == "same-native-file")
        {
            eprintln!("skipped: the temporary folder is case-sensitive");
            return;
        }

        let mut changes = recorded_change_set("ALIAS_PRESERVED");
        changes.files[0].path = "README.md".to_string();
        let selected =
            selected_change_context(&changes, Some(&project), Some("readme.md"), Some(0)).unwrap();
        assert!(selected.contains("ALIAS_PRESERVED"));
    }

    #[cfg(windows)]
    #[test]
    fn selected_change_context_separates_real_case_sensitive_ntfs_siblings() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("case-sensitive-ai-selection");
        fs::create_dir(&project).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&project)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        fs::write(project.join("README.md"), "upper").unwrap();
        fs::write(project.join("readme.md"), "lower").unwrap();
        if !fs::read_to_string(project.join("README.md")).is_ok_and(|text| text == "upper")
            || !fs::read_to_string(project.join("readme.md")).is_ok_and(|text| text == "lower")
        {
            eprintln!("skipped: case-distinct files were not preserved");
            return;
        }

        let mut changes = recorded_change_set("UPPER_NATIVE_EVIDENCE");
        changes.files[0].path = "README.md".to_string();
        let mut lower = recorded_change_set("lower_native_evidence");
        lower.files[0].path = "readme.md".to_string();
        changes.files.push(lower.files.remove(0));

        let selected =
            selected_change_context(&changes, Some(&project), Some("README.md"), Some(0)).unwrap();
        assert!(selected.contains("UPPER_NATIVE_EVIDENCE"));
        assert!(!selected.contains("lower_native_evidence"));
    }

    /// Every value below is SYNTHETIC — invented for this test, never a real
    /// credential. Each was measured passing straight through the send gate
    /// before this test existed, which means it would have been read off disk
    /// and posted to a provider.
    #[test]
    fn the_send_gate_stops_the_token_families_a_real_project_carries() {
        let must_block: &[(&str, &str)] = &[
            ("Hugging Face", "HF_TOKEN=hf_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTy"),
            ("Hugging Face bare", "hf_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTy"),
            ("GitHub app", "ghs_FIXTUREabcdefghijklmnopqrstuvwxyz01"),
            ("GitHub oauth", "gho_FIXTUREabcdefghijklmnopqrstuvwxyz01"),
            ("GitLab", "glpat-QwErTyUiOpAsDfGh12"),
            ("npm", "npm_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTy12"),
            ("Groq", "gsk_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUiOpAsDf"),
            ("xAI", "xai-QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUiOpAsDf"),
            (
                "DigitalOcean",
                "dop_v1_qwertyuiopasdfghjklzxcvbnm0123456789qwertyuiopasdfghjklzxcvb",
            ),
            // The structural gap: a field named KEY was not considered
            // secret-named at all, because the vocabulary knew only `api_key`.
            ("Azure-style named key", "AZURE_OPENAI_KEY=0123456789abcdef0123456789abcdef"),
            ("camelCase field", "const apiToken = \"0123456789abcdef0123456789abcdef\";"),
            ("bare key field", "KEY: 0123456789abcdef0123456789abcdef"),
            // Mixed case, no digits: the one shape a name and a secret share.
            ("mixed-case password", "password = \"AbCdEfGhIjKlMnOp\""),
            ("passphrase", "secret = \"correcthorsebatterystaple\""),
            (
                "connection string",
                "DATABASE_URL=postgres://app:hunter2pass@db.example.invalid:5432/app",
            ),
            (
                "Authorization header",
                "curl -H 'Authorization: Bearer QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUiOp'",
            ),
            (
                "JWT",
                "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NSJ9.QwErTyUiOpAsDfGhJkLzXcVbNm",
            ),
            ("Anthropic", "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123"),
            ("OpenRouter", "sk-or-v1-FIXTURE0123456789abcdef0123456789abcdef0123456789abcdef"),
        ];
        for (label, sample) in must_block {
            assert!(
                !secret_reasons(sample).is_empty(),
                "{label} must never reach a provider: {sample}"
            );
        }

        // The other direction matters just as much. A false positive does not
        // redact anything - it REFUSES the whole file - so an over-eager gate
        // makes the feature useless and teaches the reader to distrust it.
        let must_pass: &[(&str, &str)] = &[
            ("ordinary code", "fn main() { println!(\"hello\"); }"),
            (
                "ordinary url",
                "const apiBase = \"https://example.com/api\";",
            ),
            (
                "a hash in code",
                "const sha = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\";",
            ),
            (
                "monkey, not a key",
                "const monkeyPatchedIdentifier = \"abcdefghijklmnopqrst\";",
            ),
            (
                "a keyboard",
                "const keyboardShortcutLabel = \"ctrl+shift+alt+meta+enter\";",
            ),
            (
                "Object.keys",
                "const names = Object.keys(configurationValues);",
            ),
            (
                "a long camelCase name",
                "const apiKeyHeaderValueFactory = buildRequestHeaderFactory;",
            ),
            (
                "an acronym-led name",
                "const tokenizer = new XMLHttpRequestFactoryBuilder();",
            ),
            (
                "a long snake_case name",
                "hf_transfer_enable_environment_variable = true",
            ),
            (
                "a documented field",
                "| api_key | string | Your key for the service |",
            ),
            (
                "a URL with a user but no password",
                "remote = https://reader@example.invalid/repo.git",
            ),
            (
                "prose about tokens",
                "The token is stored by the operating system and never written to a file.",
            ),
        ];
        for (label, sample) in must_pass {
            assert!(
                secret_reasons(sample).is_empty(),
                "{label} is clean and must not be refused: {sample} -> {:?}",
                secret_reasons(sample)
            );
        }
    }

    /// The app's own knowledge, handed to the model. Without it the prompt said
    /// "explain this markdown file named reviewer.md" and the answer described
    /// the prose rather than what the file does to an agent.
    #[test]
    fn a_prompt_says_what_an_agent_file_is_for() {
        let role = |path: &str| agent_file_role(Path::new(path));

        assert!(role("C:/p/.claude/skills/pdf/SKILL.md")
            .unwrap()
            .contains("Claude Code skill"));
        assert!(role("C:/p/.codex/skills/pdf/SKILL.md")
            .unwrap()
            .contains("ChatGPT skill"));
        // A script inside a skill is the one the reader most needs named: the
        // agent runs it.
        let script = role("C:/p/.claude/skills/pdf/scripts/fill.py").unwrap();
        assert!(script.contains("RUNS"), "{script}");
        assert!(script.contains("`pdf`"), "{script}");
        assert!(role("C:/p/.claude/skills/pdf/references/fields.md")
            .unwrap()
            .contains("reference material"));

        assert!(role("C:/p/.cursor/agents/reviewer.md")
            .unwrap()
            .contains("subagent"));
        assert!(role("C:/p/.claude/commands/ship.md")
            .unwrap()
            .contains("slash command"));
        assert!(role("C:/p/.codex/rules/style.md").unwrap().contains("rule"));
        assert!(role("C:/p/.cursor/hooks/pre-edit.js")
            .unwrap()
            .contains("RUNS"));
        assert!(role("C:/p/.claude/output-styles/terse.md")
            .unwrap()
            .contains("REPLACES"));
        assert!(role("C:/p/.claude/settings.json")
            .unwrap()
            .contains("execute code"));
        assert!(role("C:/u/.claude/projects/p/memory/x.md")
            .unwrap()
            .contains("recalls"));

        assert!(role("C:/p/CLAUDE.md").unwrap().contains("project memory"));
        assert!(role("C:/p/AGENTS.md")
            .unwrap()
            .contains("AGENTS.md convention"));
        assert!(role("C:/p/GEMINI.md").unwrap().contains("Gemini"));

        // An ordinary file says nothing, so the prompt is unchanged for it.
        assert!(role("C:/p/src/main.rs").is_none());
        assert!(role("C:/p/README.md").is_none());
        assert!(role("C:/p/docs/notes.md").is_none());
    }

    /// The tree and the prompt describe the same external convention, from two
    /// languages. A tool added to one belongs in the other, and nothing else
    /// would notice if it were not.
    #[test]
    fn the_prompt_knows_the_same_tools_the_file_tree_does() {
        let tree = include_str!("../../../apps/desktop/src/ai-tool-files.ts");
        for (dir, _) in AGENT_TOOL_DIRS {
            assert!(
                tree.contains(&format!("[\"{dir}\"")),
                "{dir} is known to the prompt but not to the file tree"
            );
        }
        // Start at the `= [` so the `]` in the declaration's own type annotation
        // does not end the list before it begins.
        let listed = tree
            .split("const AGENT_TOOL_DIRS")
            .nth(1)
            .and_then(|rest| rest.split_once("= ["))
            .and_then(|(_, rest)| rest.split("];").next())
            .expect("the file tree must declare its tool directories");
        let from_tree: Vec<&str> = listed
            .split('[')
            .filter_map(|entry| entry.split('"').nth(1))
            .filter(|value| value.starts_with('.'))
            .collect();
        // Without this the loop below would pass on an empty parse, which is
        // exactly how a guard like this stops guarding anything.
        assert_eq!(
            from_tree.len(),
            AGENT_TOOL_DIRS.len(),
            "parsed {from_tree:?} from the file tree"
        );
        for directory in from_tree {
            assert!(
                AGENT_TOOL_DIRS.iter().any(|(dir, _)| *dir == directory),
                "{directory} is known to the file tree but not to the prompt"
            );
        }
    }

    #[test]
    fn identifier_words_finds_the_word_not_the_substring() {
        assert_eq!(
            identifier_words("AZURE_OPENAI_KEY"),
            ["azure", "openai", "key"]
        );
        assert_eq!(identifier_words("apiKeyHeader"), ["api", "key", "header"]);
        assert_eq!(identifier_words("monkeyPatch"), ["monkey", "patch"]);
        assert_eq!(identifier_words("keyboard"), ["keyboard"]);
        assert!(names_a_secret("AZURE_OPENAI_KEY=x"));
        assert!(names_a_secret("accessToken = x"));
        assert!(!names_a_secret("monkeyPatch = x"));
        assert!(!names_a_secret("keyboardLayout = x"));
    }

    #[test]
    fn change_personas_are_structured_honest_and_read_only() {
        let narration = change_narration_system_prompt("vibe");
        for label in ["[story]", "[why]", "[learn]", "[unknowns]"] {
            assert!(narration.contains(label));
        }
        assert!(narration.contains("must not invent intent"));
        let learning = change_learning_system_prompt("vibe");
        assert!(learning.contains("[how-to-read]"));
        assert!(learning.contains("without inventing missing line numbers"));
        let review = change_review_system_prompt("vibe");
        assert!(review.contains("[be-careful]"));
        assert!(review.contains("Do not output fixes"));

        let source = include_str!("ai_assist.rs");
        for (start, end) in [
            (
                "pub(crate) fn ai_narrate_change_set",
                "pub(crate) fn ai_explain_recorded_change",
            ),
            (
                "pub(crate) fn ai_explain_recorded_change",
                "pub(crate) fn ai_review_change_set_with_config",
            ),
            (
                "pub(crate) fn ai_review_change_set_with_config",
                "/// The rewrite persona",
            ),
        ] {
            let body = source
                .split_once(start)
                .and_then(|(_, rest)| rest.split_once(end).map(|(body, _)| body))
                .expect("AI change function body");
            assert!(body.contains("hangar_ai::explain"));
            for forbidden in [
                "write_file_content",
                "apply_value_edit",
                "edit_snapshot_restore",
                "hangar_mutation",
                "Command::new",
            ] {
                assert!(!body.contains(forbidden), "{start} contains {forbidden}");
            }
        }
    }

    #[test]
    fn an_illustrative_anthropic_prefix_does_not_hide_a_real_openai_key() {
        // Built at run time so the repository's own secret scan never sees a key-shaped literal.
        let openai = ["sk-", "proj0123456789abcdefghijklmnopqrstuvwxyzABCDEF"].concat();
        let content = format!("Anthropic keys look like `sk-ant-...`.\nOPENAI={openai}\n");
        let content = content.as_str();
        assert!(
            secret_reasons(content).contains(&"Looks like it contains a API key.".to_string()),
            "{:?}",
            secret_reasons(content)
        );
        // The Anthropic shape alone is still reported as Anthropic, not as a generic sk- key.
        let anthropic_only = [
            "k = sk-",
            "ant-api03-abcdefghijklmnopqrstuvwxyz0123456789abcdefghij",
        ]
        .concat();
        let reasons = secret_reasons(&anthropic_only);
        assert!(reasons.contains(&"Looks like it contains a Anthropic API key.".to_string()));
        assert!(!reasons.contains(&"Looks like it contains a API key.".to_string()));
    }

    #[test]
    fn secret_scanner_flags_high_signal_tokens() {
        assert!(
            !secret_reasons("const k = \"sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123\";")
                .is_empty()
        );
        assert!(!secret_reasons("token = ghp_abcdefghijklmnopqrstuvwxyz0123456789").is_empty());
        let private_key_fixture = ["-----BEGIN RSA ", "PRIVATE KEY-----\n..."].concat();
        assert!(!secret_reasons(&private_key_fixture).is_empty());
        assert!(!secret_reasons("AWS=AKIAIOSFODNN7EXAMPLE").is_empty());
        assert!(!secret_reasons("api_key = \"abcdef0123456789abcdef\"").is_empty());
        // Single-line JSON where the secret is NOT the value after the first separator (the prior
        // first-`:`-only parser missed this because the first field's value held a space).
        assert!(!secret_reasons(
            "{\"description\":\"my service\",\"api_key\":\"abcdefABCDEF0123456789mnop\"}"
        )
        .is_empty());
        // Ordinary code is not flagged.
        assert!(secret_reasons("fn main() { println!(\"hello\"); }").is_empty());
        assert!(secret_reasons("const apiBase = \"https://example.com/api\";").is_empty());
    }

    #[test]
    fn walkthrough_sectionizer_is_language_aware_bounded_and_stable() {
        let source = "use std::path::Path;\n\npub struct App {\n    ready: bool,\n}\n\nimpl App {\n    pub fn new() -> Self { Self { ready: true } }\n}\n\npub fn run() {\n    println!(\"ready\");\n}\n";
        let sections = sectionize_content("Rust", source);
        assert!(sections.len() >= 4, "{sections:#?}");
        assert!(sections
            .iter()
            .any(|section| section.summary.title.contains("pub struct App")));
        assert!(sections
            .iter()
            .any(|section| section.summary.title.contains("impl App")));
        assert!(sections
            .iter()
            .any(|section| section.summary.title.contains("pub fn run")));
        let ids: HashSet<&str> = sections
            .iter()
            .map(|section| section.summary.id.as_str())
            .collect();
        assert_eq!(ids.len(), sections.len());
        let context = compose_walkthrough_context(&sections, &[]).unwrap();
        assert!(context.len() <= READ_CAP as usize);
        assert!(context.contains("[section:"));
    }

    #[test]
    fn walkthrough_maps_the_complete_bounded_file_in_safe_batches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.ts");
        let mut source = (0..7_000)
            .map(|index| format!("const value{index} = {index};\n"))
            .collect::<String>();
        source.push_str("const finalSentinel = 'walkthrough-end';\n");
        assert!(source.len() > READ_CAP as usize);
        std::fs::write(&path, &source).unwrap();

        let material = walkthrough_material(&path).unwrap();
        assert!(material.blocked.is_empty(), "{:?}", material.blocked);
        assert!(!material.truncated);
        assert_eq!(
            material
                .sections
                .iter()
                .map(|section| section.content.as_str())
                .collect::<String>(),
            source
        );
        assert!(material
            .sections
            .iter()
            .all(|section| section.summary.context_bytes <= READ_CAP));

        let preview = ai_walkthrough_preview_for_path(&path.to_string_lossy()).unwrap();
        assert!(!preview.default_section_ids.is_empty());
        assert!(preview.default_section_ids.len() < preview.sections.len());
        let initial =
            compose_walkthrough_context(&material.sections, &preview.default_section_ids).unwrap();
        assert!(initial.len() <= READ_CAP as usize);
        let last_id = material.sections.last().unwrap().summary.id.clone();
        let final_batch = compose_walkthrough_context(&material.sections, &[last_id]).unwrap();
        assert!(final_batch.contains("finalSentinel"));
    }

    #[test]
    fn walkthrough_scans_for_secrets_beyond_the_first_provider_batch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late-secret.ts");
        let mut source = "const harmless = true;\n".repeat(4_000);
        assert!(source.len() > READ_CAP as usize);
        source.push_str("const token = 'ghp_abcdefghijklmnopqrstuvwxyz0123456789';\n");
        std::fs::write(&path, source).unwrap();

        let preview = ai_walkthrough_preview_for_path(&path.to_string_lossy()).unwrap();
        assert!(!preview.blocked.is_empty());
        assert!(preview.sections.is_empty());
    }

    #[test]
    fn hash_snippet_matches_frontend_utf16_djb2() {
        assert_eq!(hash_snippet("abc"), "b885c8b");
        assert_eq!(hash_snippet("café"), "7c9503b8");
        assert_eq!(hash_snippet("🙂"), "762864");
    }

    #[test]
    fn follow_up_preview_is_section_scoped_and_secret_gated() {
        use std::io::Write;
        let dir = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-followup-",
        )
        .unwrap();
        let path = dir.path().join("app.rs");
        std::fs::File::create(&path)
            .unwrap()
            .write_all(b"pub fn answer() -> u32 {\n    42\n}\n")
            .unwrap();
        let preview = ai_walkthrough_preview_for_path(&path.to_string_lossy()).unwrap();
        let section_id = preview.sections.first().unwrap().id.clone();
        let follow = ai_follow_up_preview_for_path(
            &path.to_string_lossy(),
            &section_id,
            &[],
            "What does this return?",
        )
        .unwrap();
        assert!(follow.send_chars > 0);
        assert!(ai_follow_up_preview_for_path(
            &path.to_string_lossy(),
            &section_id,
            &[],
            "Is ghp_abcdefghijklmnopqrstuvwxyz0123456789 used?",
        )
        .is_err());
        assert!(follow_up_system_prompt("vibe").contains("Do not propose or output edits"));
    }

    #[test]
    fn anchored_snippets_require_one_exact_match() {
        assert_eq!(
            unique_snippet_line_range("one\ntwo\nthree", "two").unwrap(),
            (2, 2)
        );
        assert!(unique_snippet_line_range("same\nsame", "same").is_err());
        assert!(unique_snippet_line_range("one", "missing").is_err());
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn gated_context_excerpt_includes_clean_but_excludes_sensitive_and_secret() {
        use std::io::Write;
        let dir =
            hangar_test_fixtures::scratch::ScratchDir::in_root(&std::env::temp_dir(), "ch-ai-ctx-")
                .unwrap();

        // A clean doc yields a bounded excerpt.
        let clean = dir.path().join("overview.md");
        std::fs::File::create(&clean)
            .unwrap()
            .write_all(b"# Overview\n\nThis project does a specific, describable thing.")
            .unwrap();
        let excerpt = gated_context_excerpt(&clean.to_string_lossy())
            .expect("a clean context file must yield an excerpt");
        assert!(excerpt.contains("Overview"));

        // A file whose bytes contain a secret is refused outright — no excerpt, no bytes.
        let secret_doc = dir.path().join("notes.md");
        std::fs::File::create(&secret_doc)
            .unwrap()
            .write_all(b"deploy key: ghp_abcdefghijklmnopqrstuvwxyz0123456789")
            .unwrap();
        assert!(
            gated_context_excerpt(&secret_doc.to_string_lossy()).is_none(),
            "a secret-bearing context file must contribute no excerpt"
        );

        // A sensitive PATH (a dotenv) is refused on the path gate before any read.
        let env = dir.path().join(".env");
        std::fs::File::create(&env)
            .unwrap()
            .write_all(b"HARMLESS=1")
            .unwrap();
        assert!(
            gated_context_excerpt(&env.to_string_lossy()).is_none(),
            "a sensitive-path context file must contribute no excerpt"
        );

        // A file that does not exist contributes nothing (best-effort), never an error.
        assert!(gated_context_excerpt(&dir.path().join("missing.md").to_string_lossy()).is_none());
    }

    #[test]
    fn utf16_secret_is_caught_or_refused_never_silently_sent() {
        use std::io::Write;
        let secret = "export ANTHROPIC_API_KEY=\"sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123\";";
        let dir = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-utf16-",
        )
        .unwrap();

        // (1) UTF-16LE WITH BOM: decoded to clean UTF-8, so the secret scanner CATCHES it.
        let mut le_bom = vec![0xFF, 0xFE];
        for u in secret.encode_utf16() {
            le_bom.extend_from_slice(&u.to_le_bytes());
        }
        let f1 = dir.path().join("config_le.ts");
        std::fs::File::create(&f1)
            .unwrap()
            .write_all(&le_bom)
            .unwrap();
        let (blocked1, _) = gate_file_content(&f1).unwrap();
        assert!(!blocked1.is_empty(), "UTF-16LE+BOM secret must be blocked");

        // (2) UTF-16LE WITHOUT BOM keeps NUL bytes -> refused as binary/non-UTF-8, and the literal
        // secret never appears contiguously in the send text. (The round-1 lossy decode used to
        // pass this through, letting the recipient recover the secret by stripping NULs.)
        let mut le_nobom = Vec::new();
        for u in secret.encode_utf16() {
            le_nobom.extend_from_slice(&u.to_le_bytes());
        }
        let f2 = dir.path().join("config_nobom.ts");
        std::fs::File::create(&f2)
            .unwrap()
            .write_all(&le_nobom)
            .unwrap();
        let (blocked2, send2) = gate_file_content(&f2).unwrap();
        assert!(!blocked2.is_empty(), "NUL-interleaved file must be refused");
        assert!(
            !send2.contains("sk-ant-"),
            "raw secret must not be in the send text"
        );
    }

    /// A real directory junction at `link` pointing at `target`.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW for test-only mklink
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }

    #[cfg(windows)]
    #[test]
    fn ai_reads_refuse_a_file_reached_through_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("notes.md"), "# Notes\n\nClean text.\n").unwrap();
        let link = dir.path().join("link");
        junction(&link, &real);

        // The direct path is readable; the same file behind the junction is not.
        assert!(gate_file_content(&real.join("notes.md")).is_ok());
        assert!(gate_walkthrough_content(&real.join("notes.md")).is_ok());
        assert!(annotation_source_for_path(&real.join("notes.md").to_string_lossy()).is_ok());
        let through = link.join("notes.md");
        assert!(gate_file_content(&through).is_err());
        assert!(gate_walkthrough_content(&through).is_err());
        assert!(annotation_source_for_path(&through.to_string_lossy()).is_err());
        #[cfg(feature = "agent_automation")]
        {
            assert!(gated_context_excerpt(&real.join("notes.md").to_string_lossy()).is_some());
            assert!(gated_context_excerpt(&through.to_string_lossy()).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn ai_reads_refuse_a_folder_swapped_for_a_junction_after_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("notes.md");
        std::fs::write(&file, "# Notes\n\nClean text.\n").unwrap();
        // What the scan saw: a plain local file.
        assert!(gate_file_content(&file).is_ok());
        assert!(annotation_source_for_path(&file.to_string_lossy()).is_ok());

        // After the scan, the folder is moved away and a junction takes its name, so
        // the recorded path now resolves through a link.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::rename(&project, &elsewhere).unwrap();
        junction(&project, &elsewhere);
        assert!(
            file.is_file(),
            "the old path still resolves, through the junction"
        );
        assert!(gate_file_content(&file).is_err());
        assert!(gate_walkthrough_content(&file).is_err());
        assert!(annotation_source_for_path(&file.to_string_lossy()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn ai_reads_refuse_a_file_replaced_by_a_symlink_after_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        std::fs::write(&file, "# Notes\n\nClean text.\n").unwrap();
        assert!(gate_file_content(&file).is_ok());
        assert!(annotation_source_for_path(&file.to_string_lossy()).is_ok());

        let target = dir.path().join("target.md");
        std::fs::write(&target, "# Elsewhere\n").unwrap();
        std::fs::remove_file(&file).unwrap();
        if std::os::windows::fs::symlink_file(&target, &file).is_err() {
            eprintln!("skipping: this account cannot create file symlinks");
            return;
        }
        assert!(gate_file_content(&file).is_err());
        assert!(gate_walkthrough_content(&file).is_err());
        assert!(annotation_source_for_path(&file.to_string_lossy()).is_err());
    }

    #[test]
    fn annotation_source_for_path_enforces_read_cap_on_open_handle() {
        let dir = tempfile::tempdir().unwrap();
        let ok_file = dir.path().join("ok.md");
        std::fs::write(&ok_file, vec![b'a'; READ_CAP as usize]).unwrap();
        assert!(annotation_source_for_path(&ok_file.to_string_lossy()).is_ok());

        let too_large = dir.path().join("too_large.md");
        std::fs::write(&too_large, vec![b'a'; READ_CAP as usize + 1]).unwrap();
        let err = annotation_source_for_path(&too_large.to_string_lossy()).unwrap_err();
        assert!(err.contains("truncated previews"), "{err}");
    }
}
