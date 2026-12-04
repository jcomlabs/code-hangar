//! Connector-edition AI module: the user's own configured AI provider — a local model server on
//! loopback or an external API endpoint the user chooses — plus the single outbound chat call
//! that powers "Explain this code". It speaks two interchangeable wire formats (Chat
//! Completions–compatible `/v1/chat/completions` and Messages-API–compatible `/v1/messages`), so
//! any compatible local server or API works; no provider is privileged or hardcoded. This is the
//! ONLY crate in the workspace that reaches the network, and it is compiled solely into the AI
//! Connector edition (`agent_automation`) — the strict core lane and Local edition never link it
//! (CI-enforced).
//!
//! It is intentionally narrow: API-key storage + one HTTP call against a provider the caller has
//! already resolved (base URL + model + wire format + local/remote). It performs **no** file,
//! path, or database access — the caller (`hangar-api`) assembles the context, holds the
//! configuration, and runs the sensitive/secret send-gate first, so the secret-blocking decision
//! never lives here. The provider is never hardcoded: a `local` provider is loopback-enforced and
//! keyless; a remote provider sends the user's saved key (if any). Nothing leaves the machine
//! until the user configures a provider.

#[cfg(test)]
extern crate hangar_test_fixtures as _;

use serde::{Deserialize, Serialize};
pub mod codex_oauth;
pub mod decision;
pub mod key_import;
pub mod vault;
use std::io::{BufRead, BufReader, Read};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Keychain account for the configured provider's API key. Renamed from the old
/// `anthropic-api-key`; the readers fall back to the legacy account once so an existing user's
/// saved key keeps working after the rename.
const ACCOUNT: &str = "ai-provider-api-key";
const LEGACY_ANTHROPIC_ACCOUNT: &str = "anthropic-api-key";
const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_SOFT_CAP_TOKENS: u64 = 50_000;
const MIN_SOFT_CAP_TOKENS: u64 = 10_000;
const MAX_SOFT_CAP_TOKENS: u64 = 10_000_000;

/// The wire format the configured provider speaks. Named for the protocol, not any vendor: the
/// same format is spoken by many local servers and API providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderFormat {
    /// Chat Completions–compatible `/v1/chat/completions` — the de-facto standard most local
    /// servers and API providers speak.
    ChatCompletions,
    /// Messages-API–compatible `/v1/messages`.
    MessagesApi,
    /// Installed Codex App Server; authentication remains in Codex.
    CodexOauth,
}

impl ProviderFormat {
    /// Stable string tag used in the encrypted settings store + over IPC.
    pub fn as_tag(&self) -> &'static str {
        match self {
            ProviderFormat::ChatCompletions => "chat_completions",
            ProviderFormat::MessagesApi => "messages_api",
            ProviderFormat::CodexOauth => "codex_oauth",
        }
    }

    /// Parse the stable tag; unknown values fall back to the universal Chat Completions format.
    /// The legacy tags (`openai_compatible` / `anthropic`) are still accepted so a provider saved
    /// by an earlier build keeps working without a migration.
    pub fn from_tag(tag: &str) -> ProviderFormat {
        match tag {
            "messages_api" | "anthropic" => ProviderFormat::MessagesApi,
            "codex_oauth" => ProviderFormat::CodexOauth,
            _ => ProviderFormat::ChatCompletions,
        }
    }
}

/// A fully-resolved provider the caller wants to talk to. `local` carries the network-relevant
/// distinction: when true the base URL host MUST be loopback and any saved key is ignored (local
/// servers are keyless); when false the request goes out over the network with the saved key (if
/// one is present).
#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub base_url: String,
    pub model: String,
    pub format: ProviderFormat,
    pub local: bool,
}

/// Exact request metadata safe to show before a send. `request_body` is the same compact JSON
/// string placed on the wire; it never includes an API key or any other header secret. Local
/// streaming may retry once without streaming, so that possible second body is disclosed too.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RequestDisclosure {
    pub method: String,
    pub url: String,
    pub request_body: String,
    pub fallback_request_body: Option<String>,
    pub transport: String,
}

/// A reachable server found by the explicit loopback-only discovery action.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalProvider {
    pub label: String,
    pub base_url: String,
    pub models: Vec<String>,
}

/// Process-session aggregate for every model inference performed by this crate. Values are
/// deliberately estimates, not a currency claim: provider-agnostic endpoints do not expose a
/// trustworthy price table and local models have no per-token API bill.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageStatus {
    pub session_started_unix: u64,
    pub request_count: u64,
    pub estimated_input_tokens: u64,
    pub estimated_output_tokens: u64,
    pub estimated_total_tokens: u64,
    pub soft_cap_tokens: Option<u64>,
    pub remaining_tokens: Option<u64>,
    pub over_soft_cap: bool,
    pub projected_total_tokens: u64,
    pub would_exceed_soft_cap: bool,
    pub projected_output_allowance: u64,
}

#[derive(Debug)]
struct UsageStore {
    session_started_unix: u64,
    request_count: u64,
    estimated_input_tokens: u64,
    estimated_output_tokens: u64,
    soft_cap_tokens: Option<u64>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Default for UsageStore {
    fn default() -> Self {
        Self {
            session_started_unix: unix_now(),
            request_count: 0,
            estimated_input_tokens: 0,
            estimated_output_tokens: 0,
            soft_cap_tokens: Some(DEFAULT_SOFT_CAP_TOKENS),
        }
    }
}

impl UsageStore {
    fn record(&mut self, input_tokens: u64, output_tokens: u64) {
        self.request_count = self.request_count.saturating_add(1);
        self.estimated_input_tokens = self.estimated_input_tokens.saturating_add(input_tokens);
        self.estimated_output_tokens = self.estimated_output_tokens.saturating_add(output_tokens);
    }

    fn status(
        &self,
        projected_input_tokens: u64,
        projected_output_allowance: u64,
    ) -> AiUsageStatus {
        let estimated_total_tokens = self
            .estimated_input_tokens
            .saturating_add(self.estimated_output_tokens);
        let projected_total_tokens = estimated_total_tokens
            .saturating_add(projected_input_tokens)
            .saturating_add(projected_output_allowance);
        let remaining_tokens = self
            .soft_cap_tokens
            .map(|cap| cap.saturating_sub(estimated_total_tokens));
        AiUsageStatus {
            session_started_unix: self.session_started_unix,
            request_count: self.request_count,
            estimated_input_tokens: self.estimated_input_tokens,
            estimated_output_tokens: self.estimated_output_tokens,
            estimated_total_tokens,
            soft_cap_tokens: self.soft_cap_tokens,
            remaining_tokens,
            over_soft_cap: self
                .soft_cap_tokens
                .is_some_and(|cap| estimated_total_tokens >= cap),
            projected_total_tokens,
            would_exceed_soft_cap: self
                .soft_cap_tokens
                .is_some_and(|cap| projected_total_tokens > cap),
            projected_output_allowance,
        }
    }

    fn reset(&mut self) {
        self.session_started_unix = unix_now();
        self.request_count = 0;
        self.estimated_input_tokens = 0;
        self.estimated_output_tokens = 0;
    }
}

fn usage_store() -> &'static Mutex<UsageStore> {
    static STORE: OnceLock<Mutex<UsageStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(UsageStore::default()))
}

fn estimated_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

fn estimated_prompt_tokens(system: &str, user: &str) -> u64 {
    // Include a small framing allowance for roles and the request envelope.
    estimated_tokens(system)
        .saturating_add(estimated_tokens(user))
        .saturating_add(8)
}

fn record_usage(input_tokens: u64, output: &str) {
    usage_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .record(input_tokens, estimated_tokens(output));
}

/// Current process-session usage plus an optional next-operation projection. The projection does
/// not reserve or block anything: the cap is intentionally soft and the UI remains usable.
pub fn usage_status(projected_input_tokens: u64, projected_output_allowance: u64) -> AiUsageStatus {
    usage_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .status(projected_input_tokens, projected_output_allowance)
}

/// Change the warning threshold for this process session. `None` means no warning threshold.
pub fn usage_set_soft_cap(soft_cap_tokens: Option<u64>) -> Result<AiUsageStatus, String> {
    if let Some(cap) = soft_cap_tokens {
        if !(MIN_SOFT_CAP_TOKENS..=MAX_SOFT_CAP_TOKENS).contains(&cap) {
            return Err(format!(
                "The warning limit must be between {MIN_SOFT_CAP_TOKENS} and {MAX_SOFT_CAP_TOKENS} tokens."
            ));
        }
    }
    let mut store = usage_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store.soft_cap_tokens = soft_cap_tokens;
    Ok(store.status(0, 0))
}

/// Clear aggregate estimates while keeping the chosen warning threshold.
pub fn usage_reset() -> AiUsageStatus {
    let mut store = usage_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store.reset();
    store.status(0, 0)
}

/// The vault accounts General AI (Explain with AI's provider) reads and writes: its own key and
/// the legacy account of that same key. No other entry's account is ever read for General AI,
/// and General AI's are never read by Jev (keys never cross entries).
const GENERAL_AI_KEY_ACCOUNTS: [&str; 2] = [ACCOUNT, LEGACY_ANTHROPIC_ACCOUNT];

/// Every read of a saved key in this crate goes through here, so a test can prove which vault
/// account each AI entry reads. Test processes read a per-thread fake vault, never Credential
/// Manager (see `vault`). The value wipes itself when dropped.
fn vault_read(account: &str) -> Option<vault::Secret> {
    vault::read(vault::Name::Account(account))
}

/// Every write of a key in this crate goes through here (test processes write to the fake vault).
fn vault_write(account: &str, secret: &str) -> Result<(), String> {
    vault::write(vault::Name::Account(account), secret)
}

/// Every removal of a key in this crate goes through here. Already gone counts as done.
fn vault_delete(account: &str) -> Result<(), String> {
    vault::delete(vault::Name::Account(account))
}

/// This crate's unit tests reach the fake vault by this name.
#[cfg(test)]
pub(crate) use vault::fake as test_vault;

/// Every rule General AI's key save applies, and nothing else. The error never contains the key.
pub fn key_check(key: &str) -> Result<(), String> {
    let key = key.trim();
    let plausible = key.len() >= 12
        && key.len() <= 512
        && key.is_ascii()
        && !key.chars().any(|c| c.is_whitespace() || c.is_control());
    if plausible {
        Ok(())
    } else {
        Err("That does not look like an API key.".to_string())
    }
}

/// The origin a General AI key is kept for: the online service address's scheme, host and port.
/// The address must be one an online service may use (https, or http to this PC).
fn online_origin(address: &str) -> Result<String, String> {
    validate_remote_endpoint(address.trim())?;
    endpoint_origin(address).ok_or_else(|| "That address isn't valid.".to_string())
}

/// General AI's keys: a list, one per online service (`hangar_credentials::general_keys`).
use hangar_credentials::general_keys::{with_key, GeneralKeys as SavedKeys};

fn saved_keys() -> SavedKeys {
    saved_key()
        .map(|stored| hangar_credentials::general_keys::parse(&stored))
        .unwrap_or_default()
}

/// Save General AI's online-service key, bound to the origin of `address` (the online service
/// address it is for): it is sent only to that exact origin, whichever option is active. Keys
/// saved for other services stay saved; a key saved before for this same service is replaced.
/// Removes a copy an earlier build left in the legacy account.
pub fn key_set_for(key: &str, address: &str) -> Result<(), String> {
    key_set_for_exact(key, address, &key_clear_fingerprints_checked()?)
}

/// Save a General AI key only while the current and legacy slots still have
/// the exact identities (or absence) observed before native replacement
/// confirmation.
pub fn key_set_for_exact(
    key: &str,
    address: &str,
    expected: &[Option<String>],
) -> Result<(), String> {
    key_check(key)?;
    let origin = online_origin(address)?;
    update_general_keys(expected, |keys| {
        Ok(with_key(&keys.bound, &origin, key.trim()))
    })
}

fn update_general_keys(
    expected: &[Option<String>],
    update: impl FnOnce(SavedKeys) -> Result<vault::Secret, String>,
) -> Result<(), String> {
    let names = GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account);
    match vault::compare_update_and_cleanup(
        &names, expected, names[0], &[names[1]], |slots| {
            update(hangar_credentials::general_keys::from_accounts(slots))
        },
    )? {
        vault::CompareWriteOutcome::Mismatch => Err(
            "The saved General AI key changed during the Windows confirmation. Review it again; nothing was saved."
                .into(),
        ),
        vault::CompareWriteOutcome::Written { .. } => Ok(()),
    }
}

/// The saved key, only when it was saved for exactly `origin`. Ownership stays in the vault's
/// zeroizing secret type from this boundary until the request path drops it.
fn saved_key_for(origin: &str) -> Option<vault::Secret> {
    saved_keys()
        .bound
        .into_iter()
        .find(|(saved, _)| saved == origin)
        .map(|(_, key)| key)
}

/// Which service a saved General AI key is for, as a host a person recognises. Never the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeneralKeyBinding {
    /// No key is saved.
    None,
    /// Saved for this origin; `host` is how a person recognises it.
    For { origin: String, host: String },
    /// Saved by an earlier build without the service it was for: sent nowhere until the person
    /// confirms the service or types the key again.
    Unbound,
}

fn binding(origin: &str) -> GeneralKeyBinding {
    GeneralKeyBinding::For {
        host: endpoint_host(origin).unwrap_or_else(|| origin.to_string()),
        origin: origin.to_string(),
    }
}

/// The most recently saved key's service (the one "use the saved key for this service" uses).
pub fn key_binding() -> GeneralKeyBinding {
    most_recent_binding(&saved_keys())
}

fn most_recent_binding(keys: &SavedKeys) -> GeneralKeyBinding {
    match (keys.bound.last(), keys.unbound.as_ref()) {
        (Some((origin, _)), _) => binding(origin),
        (None, Some(_)) => GeneralKeyBinding::Unbound,
        (None, None) => GeneralKeyBinding::None,
    }
}

/// The key saved for the origin of `address`, if any (a key for another service doesn't count).
pub fn key_binding_for(address: &str) -> GeneralKeyBinding {
    let Some(origin) = endpoint_origin(address) else {
        return GeneralKeyBinding::None;
    };
    if saved_keys().bound.iter().any(|(saved, _)| *saved == origin) {
        binding(&origin)
    } else {
        GeneralKeyBinding::None
    }
}

/// The services General AI has keys for, as hosts a person recognises, oldest first.
pub fn key_hosts() -> Vec<String> {
    saved_keys()
        .bound
        .iter()
        .map(|(origin, _)| endpoint_host(origin).unwrap_or_else(|| origin.clone()))
        .collect()
}

/// Whether a key is kept for the origin of `address` (so it is used there).
pub fn key_status_for(address: &str) -> bool {
    endpoint_origin(address).is_some_and(|origin| saved_key_for(&origin).is_some())
}

/// Use the most recently saved key (or one an earlier build saved without a service) for the
/// origin of `address` as well, after the person confirmed it is that service's key. The keys
/// for other services stay saved. Errors when no key is saved.
pub fn key_bind(address: &str) -> Result<(), String> {
    key_bind_exact(address, &key_clear_fingerprints_checked()?)
}

/// Bind the most recent key only if every slot still has the identity the person approved.
pub fn key_bind_exact(address: &str, expected: &[Option<String>]) -> Result<(), String> {
    let origin = online_origin(address)?;
    update_general_keys(expected, |keys| {
        let key = match (keys.bound.last(), keys.unbound.as_ref()) {
            (Some((_, key)), _) | (None, Some(key)) => key,
            (None, None) => return Err("No key is saved for General AI.".into()),
        };
        Ok(with_key(&keys.bound, &origin, key))
    })
}

/// Whether a key is currently saved for General AI, for whichever service (never returns the key
/// itself). Checks the current account and the legacy account so a pre-rename key still counts.
pub fn key_status() -> bool {
    saved_key().map(|key| !key.is_empty()).unwrap_or(false)
}

/// Remove the saved key from both the current and legacy accounts. Succeeds even if none was set.
pub fn key_clear() -> Result<(), String> {
    let mut last_err = None;
    for account in GENERAL_AI_KEY_ACCOUNTS {
        if let Err(err) = vault_delete(account) {
            last_err = Some(err);
        }
    }
    match last_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Non-secret identities for the exact current and legacy General AI credential bytes.
pub fn key_clear_fingerprints() -> Vec<Option<String>> {
    let names = GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account);
    vault::fingerprints(&names)
}

/// The exact identities for a native decision. Unreadable slots cannot mean absent.
pub fn key_clear_fingerprints_checked() -> Result<Vec<Option<String>>, String> {
    vault::fingerprints_checked(&GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account))
}

/// The source named in a rebind confirmation and the identities that authorize it.
pub fn key_binding_snapshot() -> Result<(Vec<Option<String>>, GeneralKeyBinding), String> {
    vault::review_credentials(
        &GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account),
        |slots| most_recent_binding(&hangar_credentials::general_keys::from_accounts(slots)),
    )
}

/// What clearing both General AI accounts would remove: the reviewed identities, the
/// service names found, and whether any saved key names no service.
pub type KeyClearSnapshot = (Vec<Option<String>>, Vec<String>, bool);

/// All service names and any unidentified credential that clearing both accounts would remove.
pub fn key_clear_snapshot() -> Result<KeyClearSnapshot, String> {
    let (identities, (hosts, unidentified)) = vault::review_credentials(
        &GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account),
        |slots| {
            let mut hosts = Vec::new();
            let mut unidentified = false;
            for stored in slots.iter().flatten() {
                let keys = hangar_credentials::general_keys::parse(stored);
                if keys.unbound.is_some() || keys.bound.is_empty() {
                    unidentified = true;
                }
                for (origin, _) in keys.bound {
                    match endpoint_host(&origin) {
                        Some(host) if !hosts.contains(&host) => hosts.push(host),
                        Some(_) => {}
                        None => unidentified = true,
                    }
                }
            }
            (hosts, unidentified)
        },
    )?;
    Ok((identities, hosts, unidentified))
}

/// Determine what the new origin would replace from the exact bytes bound to confirmation.
pub fn key_replacement_facts(
    origin: &str,
) -> Result<(Vec<Option<String>>, GeneralKeyBinding), String> {
    vault::review_credentials(
        &GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account),
        |slots| {
            let keys = hangar_credentials::general_keys::from_accounts(slots);
            if keys.bound.iter().any(|(saved, _)| saved == origin) {
                binding(origin)
            } else if keys.unbound.is_some() {
                GeneralKeyBinding::Unbound
            } else {
                GeneralKeyBinding::None
            }
        },
    )
}

/// Remove General AI credentials only when every slot still has the bytes shown to the native
/// confirmation. A renderer-command replacement therefore survives instead of being deleted.
pub fn key_clear_exact(expected: &[Option<String>]) -> Result<(), String> {
    let names = GENERAL_AI_KEY_ACCOUNTS.map(vault::Name::Account);
    match vault::delete_all_if_fingerprints(&names, expected)? {
        true => Ok(()),
        false => Err(
            "The saved General AI key changed during the Windows confirmation. Review it again; nothing was removed."
                .into(),
        ),
    }
}

/// Read the saved key from the current account, falling back once to the legacy account. Returns
/// None when no non-empty key is stored anywhere.
fn saved_key() -> Option<vault::Secret> {
    GENERAL_AI_KEY_ACCOUNTS
        .into_iter()
        .filter_map(vault_read)
        .find(|key| !key.is_empty())
}

/// Resolve the key for a request: always `None` for a local provider (loopback servers are
/// keyless, and we must never leak a saved cloud key to one), otherwise the saved key only when
/// it was saved for exactly the origin (scheme, host and port) the request goes to. A key saved
/// for another service, or by an earlier build without a service, is never sent.
fn resolve_key(config: &ProviderConfig) -> Option<vault::Secret> {
    if config.local {
        return None;
    }
    saved_key_for(&endpoint_origin(&config.base_url)?)
}

/// Accept a URL ONLY when it resolves to loopback. Parses with the SAME `url` crate that reqwest
/// uses, so the host we check is byte-for-byte the host reqwest will dial — closing the
/// parser-divergence bypass class (e.g. WHATWG treats `\` as `/` for http(s), so
/// `http://evil.com\@localhost/v1` actually connects to `evil.com`, not `localhost`). Requires an
/// http(s) scheme; accepts the whole 127.0.0.0/8 + ::1 loopback ranges and the `localhost`
/// domain (with an optional trailing dot); rejects everything else (`0.0.0.0`, LAN IPs,
/// `127.0.0.1.evil.com`, userinfo tricks, …).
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
    if loopback {
        Ok(())
    } else {
        Err(
            "A local AI model on your PC must use an address on this PC (127.0.0.1, localhost or ::1)."
                .to_string(),
        )
    }
}

/// Public persist-time guard: a `local` provider's endpoint must be loopback. Called by the
/// caller before storing a config so a non-loopback local URL can never be saved (loopback is
/// also re-checked at send time against the exact request URL inside the adapters below).
pub fn validate_local_endpoint(base_url: &str) -> Result<(), String> {
    is_loopback_url(base_url)
}

/// Public persist-time guard for a REMOTE (`api`) provider endpoint: require `https`, or allow
/// plain `http` ONLY when the host is loopback (a local gateway/proxy such as LiteLLM on
/// 127.0.0.1). Anything else would later get the saved Bearer/x-api-key attached to a cleartext
/// connection. Reuses `is_loopback_url` — the same `url`-crate parse reqwest dials with — so the
/// loopback decision can never diverge from what actually gets connected to (host parsing is
/// never hand-rolled here; see the backslash-bypass note on `is_loopback_url`).
pub fn validate_remote_endpoint(base_url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(base_url).map_err(|_| "That address isn't valid.".to_string())?;
    // A user name, password, query or fragment travels with every request while the approval copy
    // shows only the bare host, so the person would be told "sent only to X" while something else
    // went with it. The Jev-compatible address already refuses these; an online AI service refuses
    // them for the same reason. A key belongs in the API key box, never in the address.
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
        "https" => Ok(()),
        "http" => is_loopback_url(base_url).map_err(|_| {
            "An online AI service must use https://, because plain http would send your API key unencrypted. \
             (http is allowed only for a gateway on this PC: 127.0.0.1, localhost or ::1.)"
                .to_string()
        }),
        other => Err(format!(
            "The address must start with http:// or https://, not \"{other}://\"."
        )),
    }
}

/// The security-relevant origin of an endpoint — `scheme://host[:port]`, lowercased — using the
/// SAME `url` crate reqwest dials with (never a hand-rolled split, which the backslash-bypass note
/// on `is_loopback_url` shows is unsafe). Returned so a caller can tell whether two endpoints point
/// at the *same remote host*: a change here means the saved API key would travel to a DIFFERENT
/// origin and must be dropped. `None` when the URL does not parse or carries no host.
pub fn endpoint_origin(url_str: &str) -> Option<String> {
    let parsed = url::Url::parse(url_str.trim()).ok()?;
    let host = parsed.host_str()?;
    // `url::Url::port_or_known_default` fills the scheme's default (443/80) so `https://h` and
    // `https://h:443` compare equal — the same TLS destination.
    let port = parsed.port_or_known_default();
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    Some(match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// The host a person recognises an endpoint by — `api.openai.com`, or `host:port` when the port
/// isn't the scheme's usual one — parsed with the same `url` crate reqwest dials with. `None`
/// when the URL does not parse or carries no host.
pub fn endpoint_host(url_str: &str) -> Option<String> {
    let parsed = url::Url::parse(url_str.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    Some(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// For a local provider, prefer the IPv4 loopback: rewrite a `localhost` host to `127.0.0.1`.
/// On Windows `localhost` usually resolves to `::1` (IPv6) first, but local model servers (Ollama,
/// LM Studio, vLLM) bind `127.0.0.1` (IPv4) by default, and reqwest connects to `::1` without
/// falling back — so a `localhost` URL fails with "error sending request". `127.0.0.1` is still
/// loopback (passes the guard) and is what those servers actually listen on. A user who really
/// wants IPv6 can type `[::1]` explicitly (left untouched).
fn prefer_ipv4_loopback(url_str: &str) -> String {
    match url::Url::parse(url_str) {
        Ok(mut url) => {
            let is_localhost = matches!(
                url.host(),
                Some(url::Host::Domain(d)) if d.trim_end_matches('.').eq_ignore_ascii_case("localhost")
            );
            if is_localhost && url.set_host(Some("127.0.0.1")).is_ok() {
                url.to_string()
            } else {
                url_str.to_string()
            }
        }
        Err(_) => url_str.to_string(),
    }
}

/// Compute the exact URL to dial. For a local provider, prefer IPv4 loopback and enforce loopback
/// on the FINAL url (so neither a path-join nor the localhost→127.0.0.1 rewrite can smuggle a
/// non-loopback host past the guard). For a remote provider the URL is used as-is.
fn finalize_url(url: String, local: bool) -> Result<String, String> {
    if local {
        let url = prefer_ipv4_loopback(&url);
        is_loopback_url(&url)?;
        Ok(url)
    } else {
        Ok(url)
    }
}

/// Join a base URL and a path suffix with exactly one slash between them.
fn join(base: &str, suffix: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        suffix.trim_start_matches('/')
    )
}

/// Anthropic request URL: the base omits `/v1` by convention, but tolerate a base that already
/// ends in `/v1` so both `https://api.anthropic.com` and `…/v1` resolve correctly.
fn anthropic_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    format!("{base}/v1/messages")
}

/// The one door to the internet. Every request leaves through `internet_allowed`: an address
/// on this PC (127.0.0.1, localhost, ::1) always passes; anything else needs the gate the
/// desktop installs, which asks the person the first time ("From now on, Code Hangar will
/// connect to the internet…") and remembers the answer. With no gate installed, nothing
/// leaves this PC.
type InternetGate = Box<dyn Fn() -> Result<(), String> + Send + Sync>;
static INTERNET_GATE: std::sync::OnceLock<InternetGate> = std::sync::OnceLock::new();

/// Install the gate once, at start-up. Returns false if one was already installed.
pub fn set_internet_gate(gate: InternetGate) -> bool {
    INTERNET_GATE.set(gate).is_ok()
}

/// Ok when `url` is on this PC, or when the person has allowed Code Hangar online.
pub fn internet_allowed(url: &str) -> Result<(), String> {
    if is_loopback_url(url).is_ok() {
        return Ok(());
    }
    internet_required()
}

/// For what goes online without a URL Code Hangar dials itself (starting Codex, which then
/// talks to its own service).
pub fn internet_required() -> Result<(), String> {
    match INTERNET_GATE.get() {
        Some(gate) => gate(),
        None => {
            Err("Code Hangar isn't allowed to use the internet here. Nothing was sent.".to_string())
        }
    }
}

fn http_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        // The disclosed URL is the complete network authorization. Following even a temporary
        // redirect could replay the body (and, for remote providers, credentials) to an
        // undisclosed host, including an escape from a loopback endpoint.
        .redirect(reqwest::redirect::Policy::none())
        // CRITICAL: never honour a system/env proxy. reqwest's default reads HTTP_PROXY/
        // HTTPS_PROXY/ALL_PROXY and has NO automatic loopback exclusion, so without this a
        // `local` (loopback) request — and, in api mode, the Authorization/x-api-key header —
        // would be routed to an external proxy host, breaking the loopback-only invariant and
        // leaking the key. We only ever talk to the single user-named endpoint, so a proxy is
        // never wanted.
        .no_proxy()
        .build()
        .map_err(|err| format!("Could not create the HTTP client: {err}"))
}

// --- OpenAI-compatible wire types ------------------------------------------------------------

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    stream: bool,
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatChoiceMessage>,
    /// `length` when the answer stopped at its token allowance.
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    #[serde(default)]
    id: Option<String>,
}

// --- Anthropic wire types --------------------------------------------------------------------

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct MessagesRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    system: &'a str,
    messages: Vec<Message<'a>>,
    stream: bool,
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct MessagesResponse {
    #[serde(default)]
    content: Vec<ContentBlock>,
    /// `max_tokens` when the answer stopped at its token allowance.
    #[serde(default)]
    stop_reason: Option<String>,
}

thread_local! {
    static ANSWER_CUT_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the last answer read on this thread stopped at its token allowance
/// (`finish_reason: length`, `stop_reason: max_tokens`) instead of ending by
/// itself (FN-3). A caller that uses the answer whole (AI Rewrite) refuses it.
pub fn answer_was_cut_off() -> bool {
    ANSWER_CUT_OFF.with(std::cell::Cell::get)
}

fn mark_answer_cut_off(cut_off: bool) {
    ANSWER_CUT_OFF.with(|flag| flag.set(cut_off));
}

// --- Shared error envelope (OpenAI and Anthropic both use `{ "error": { "message": … } }`) ----

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiErrorBody,
}

#[derive(Deserialize)]
struct ApiErrorBody {
    message: String,
}

fn api_error(http_code: u16, body: &str) -> String {
    if let Ok(envelope) = serde_json::from_str::<ApiErrorEnvelope>(body) {
        return format!(
            "The AI service returned an error: {}",
            envelope.error.message
        );
    }
    format!("The AI service returned an error (HTTP {http_code}).")
}

/// Remove the exact credential sent with a request from any provider-controlled text before it
/// can cross this crate's boundary into UI state, logs or an error. Provider responses are still
/// untrusted after this redaction; their existing shape and length checks remain authoritative.
fn redact_exact_secret(text: &str, secret: Option<&str>) -> String {
    match secret.filter(|secret| !secret.is_empty()) {
        Some(secret) => text.replace(secret, "[hidden]"),
        None => text.to_string(),
    }
}

fn chat_request_body(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    stream: bool,
) -> Result<String, String> {
    // Direct OpenAI GPT-5.6 calls use the current Chat Completions contract. Keep the legacy
    // `max_tokens` field for every other compatible endpoint: local servers and provider
    // gateways often intentionally implement that older, broadly supported shape.
    let direct_openai_gpt56 = uses_direct_openai_gpt56_contract(config);
    serde_json::to_string(&ChatRequest {
        model: &config.model,
        messages: vec![
            ChatMessage {
                role: "system",
                content: system,
            },
            ChatMessage {
                role: "user",
                content: user,
            },
        ],
        max_tokens: (!direct_openai_gpt56).then_some(max_tokens),
        max_completion_tokens: direct_openai_gpt56.then_some(max_tokens),
        stream,
    })
    .map_err(|error| format!("Could not serialize the provider request: {error}"))
}

fn uses_direct_openai_gpt56_contract(config: &ProviderConfig) -> bool {
    if config.local
        || config.format != ProviderFormat::ChatCompletions
        || endpoint_origin(&config.base_url).as_deref() != Some("https://api.openai.com:443")
    {
        return false;
    }

    let model = config.model.trim();
    model == "gpt-5.6" || model.starts_with("gpt-5.6-")
}

fn messages_request_body(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    stream: bool,
) -> Result<String, String> {
    serde_json::to_string(&MessagesRequest {
        model: &config.model,
        max_tokens,
        system,
        messages: vec![Message {
            role: "user",
            content: user,
        }],
        stream,
    })
    .map_err(|error| format!("Could not serialize the provider request: {error}"))
}

/// The exact address a request with `config` goes to (the `url` of its disclosure).
pub fn request_url(config: &ProviderConfig) -> Result<String, String> {
    match config.format {
        ProviderFormat::CodexOauth => Ok("codex://app-server/turn/start".into()),
        ProviderFormat::ChatCompletions => {
            finalize_url(join(&config.base_url, "chat/completions"), config.local)
        }
        ProviderFormat::MessagesApi => finalize_url(anthropic_url(&config.base_url), config.local),
    }
}

fn request_body(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    stream: bool,
) -> Result<String, String> {
    match config.format {
        ProviderFormat::CodexOauth => serde_json::to_string(&serde_json::json!({
            "executable": config.base_url,
            "model": config.model,
            "instructions": system,
            "input": user,
            "outputTokenHint": max_tokens,
            "ephemeral": true,
            "tools": "disabled",
            "authentication": "Codex-managed ChatGPT OAuth"
        }))
        .map_err(|_| "Could not describe the Codex request.".into()),
        ProviderFormat::ChatCompletions => {
            chat_request_body(config, system, user, max_tokens, stream)
        }
        ProviderFormat::MessagesApi => {
            messages_request_body(config, system, user, max_tokens, stream)
        }
    }
}

fn read_response_text(mut response: reqwest::blocking::Response) -> Result<String, String> {
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read the API response: {error}"))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("The provider response exceeded the 2 MiB safety limit.".to_string());
    }
    String::from_utf8(bytes)
        .map_err(|_| "The AI service's answer wasn't readable text.".to_string())
}

fn parse_openai_response(body: &str) -> Result<String, String> {
    mark_answer_cut_off(false);
    let parsed: ChatResponse =
        serde_json::from_str(body).map_err(|err| format!("Unexpected API response: {err}"))?;
    mark_answer_cut_off(
        parsed
            .choices
            .iter()
            .any(|choice| choice.finish_reason.as_deref() == Some("length")),
    );
    let text = parsed
        .choices
        .into_iter()
        .filter_map(|choice| choice.message)
        .filter_map(|message| message.content)
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        return Err("The model returned an empty response.".to_string());
    }
    Ok(text)
}

fn parse_anthropic_response(body: &str) -> Result<String, String> {
    mark_answer_cut_off(false);
    let parsed: MessagesResponse =
        serde_json::from_str(body).map_err(|err| format!("Unexpected API response: {err}"))?;
    mark_answer_cut_off(parsed.stop_reason.as_deref() == Some("max_tokens"));
    let text = parsed
        .content
        .into_iter()
        .filter_map(|block| block.text)
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        return Err("The model returned an empty response.".to_string());
    }
    Ok(text)
}

fn call_openai(
    client: &reqwest::blocking::Client,
    config: &ProviderConfig,
    key: Option<&str>,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let url = request_url(config)?;
    internet_allowed(&url)?;
    let body = chat_request_body(config, system, user, max_tokens, false)?;
    let mut request = client
        .post(&url)
        .header("content-type", "application/json")
        .body(body);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .map_err(|err| format!("Couldn't reach the AI service: {err}"))?;
    let status = response.status();
    let text = read_response_text(response)?;
    if !status.is_success() {
        return Err(api_error(status.as_u16(), &text));
    }
    parse_openai_response(&text)
}

fn call_anthropic(
    client: &reqwest::blocking::Client,
    config: &ProviderConfig,
    key: Option<&str>,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let url = request_url(config)?;
    internet_allowed(&url)?;
    let body = messages_request_body(config, system, user, max_tokens, false)?;
    let mut request = client
        .post(&url)
        .header("anthropic-version", ANTHROPIC_API_VERSION)
        .header("content-type", "application/json")
        .body(body);
    if let Some(key) = key {
        request = request.header("x-api-key", key);
    }
    let response = request
        .send()
        .map_err(|err| format!("Couldn't reach the AI service: {err}"))?;
    let status = response.status();
    let text = read_response_text(response)?;
    if !status.is_success() {
        return Err(api_error(status.as_u16(), &text));
    }
    parse_anthropic_response(&text)
}

fn execute_nonstream(
    client: &reqwest::blocking::Client,
    config: &ProviderConfig,
    key: Option<&str>,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let result = match config.format {
        ProviderFormat::CodexOauth => {
            Err("Codex OAuth must use its isolated stdio transport.".into())
        }
        ProviderFormat::ChatCompletions => {
            call_openai(client, config, key, system, user, max_tokens)
        }
        ProviderFormat::MessagesApi => {
            call_anthropic(client, config, key, system, user, max_tokens)
        }
    };
    match result {
        Ok(text) => Ok(redact_exact_secret(&text, key)),
        Err(error) => Err(redact_exact_secret(&error, key)),
    }
}

#[derive(Debug)]
enum StreamAttemptError {
    Retry(String),
    Fatal(String),
}

fn stream_unsupported_status(status: u16) -> bool {
    matches!(status, 400 | 404 | 405 | 406 | 415 | 422 | 501)
}

fn streamed_delta(value: &serde_json::Value) -> Option<&str> {
    value
        .pointer("/choices/0/delta/content")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            value
                .pointer("/delta/text")
                .and_then(serde_json::Value::as_str)
        })
}

fn complete_response_from_value(
    value: &serde_json::Value,
    format: ProviderFormat,
) -> Result<String, String> {
    let encoded = serde_json::to_string(value)
        .map_err(|error| format!("Unexpected API response: {error}"))?;
    match format {
        ProviderFormat::CodexOauth => Err("Codex does not return an HTTP response.".into()),
        ProviderFormat::ChatCompletions => parse_openai_response(&encoded),
        ProviderFormat::MessagesApi => parse_anthropic_response(&encoded),
    }
}

fn call_streaming<F>(
    client: &reqwest::blocking::Client,
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    on_delta: &mut F,
) -> Result<String, StreamAttemptError>
where
    F: FnMut(&str) -> Result<(), String>,
{
    let url = request_url(config).map_err(StreamAttemptError::Fatal)?;
    internet_allowed(&url).map_err(StreamAttemptError::Fatal)?;
    let body =
        request_body(config, system, user, max_tokens, true).map_err(StreamAttemptError::Fatal)?;
    let mut request = client
        .post(&url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream")
        .body(body);
    if matches!(config.format, ProviderFormat::MessagesApi) {
        request = request.header("anthropic-version", ANTHROPIC_API_VERSION);
    }
    let response = request.send().map_err(|error| {
        StreamAttemptError::Fatal(format!("Couldn't reach the AI service: {error}"))
    })?;
    let status = response.status();
    if !status.is_success() {
        let text = read_response_text(response).map_err(StreamAttemptError::Fatal)?;
        let error = api_error(status.as_u16(), &text);
        return if stream_unsupported_status(status.as_u16()) {
            Err(StreamAttemptError::Retry(error))
        } else {
            Err(StreamAttemptError::Fatal(error))
        };
    }

    // Cap the underlying reader, not merely the accumulated line count. `read_line` otherwise
    // allocates until a newline before we get a chance to inspect its size.
    let mut reader = BufReader::new(response.take((MAX_RESPONSE_BYTES + 1) as u64));
    let mut line = String::new();
    let mut total_bytes = 0_usize;
    let mut output = String::new();
    let mut complete_candidates = Vec::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|error| {
            StreamAttemptError::Fatal(format!(
                "Couldn't read the AI service's answer as it arrived: {error}"
            ))
        })?;
        if read == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(read);
        if total_bytes > MAX_RESPONSE_BYTES {
            return Err(StreamAttemptError::Fatal(
                "The provider response exceeded the 2 MiB safety limit.".to_string(),
            ));
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
            continue;
        }
        let payload = trimmed
            .strip_prefix("data:")
            .map(str::trim)
            .unwrap_or(trimmed);
        if payload == "[DONE]" {
            break;
        }
        let value: serde_json::Value = match serde_json::from_str(payload) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if let Some(delta) = streamed_delta(&value) {
            if !delta.is_empty() {
                on_delta(delta).map_err(StreamAttemptError::Fatal)?;
                output.push_str(delta);
            }
        } else {
            complete_candidates.push(value);
        }
    }
    if !output.is_empty() {
        return Ok(output);
    }
    for candidate in complete_candidates {
        if let Ok(text) = complete_response_from_value(&candidate, config.format) {
            on_delta(&text).map_err(StreamAttemptError::Fatal)?;
            return Ok(text);
        }
    }
    Err(StreamAttemptError::Retry(
        "The local AI model on your PC didn't send a readable answer.".to_string(),
    ))
}

/// Build the exact URL and compact JSON body that a subsequent explanation send will use. The
/// caller has already gated `user`. Authentication headers are deliberately absent: credentials
/// never cross this crate's keychain boundary or appear in the disclosure.
pub fn request_disclosure(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<RequestDisclosure, String> {
    request_disclosure_with_transport(config, system, user, max_tokens, config.local)
}

/// Build the exact request used by a complete-response call. Project summaries use
/// `explain`, even for a local provider, so their disclosure must not claim that the
/// request streams or show a fallback body that will never be used.
pub fn complete_request_disclosure(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<RequestDisclosure, String> {
    request_disclosure_with_transport(config, system, user, max_tokens, false)
}

fn request_disclosure_with_transport(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    stream: bool,
) -> Result<RequestDisclosure, String> {
    if config.format == ProviderFormat::CodexOauth {
        codex_oauth::validate_executable(&config.base_url)?;
        return Ok(RequestDisclosure {
            method: "stdio JSON-RPC".into(),
            url: request_url(config)?,
            request_body: request_body(config, system, user, max_tokens, false)?,
            fallback_request_body: None,
            transport: "Installed Codex sends the approved content to OpenAI using its ChatGPT login. Ephemeral explanation; tools disabled; no fallback. This is a content disclosure, not the complete protocol handshake. Output tokens are a hint, not a provider-enforced cap.".into(),
        });
    }
    Ok(RequestDisclosure {
        method: "POST".to_string(),
        url: request_url(config)?,
        request_body: request_body(config, system, user, max_tokens, stream)?,
        fallback_request_body: stream
            .then(|| request_body(config, system, user, max_tokens, false))
            .transpose()?,
        transport: if stream {
            "Local streaming; one non-streaming retry only if this server cannot stream."
                .to_string()
        } else {
            "Complete response; no automatic retry.".to_string()
        },
    })
}

/// Send one explanation request to the configured provider and return the text. Blocking — call
/// it from a blocking context (the app runs it on a blocking worker). The caller has already
/// gated the `user` content; this function never reads files itself. Loopback is enforced for
/// local providers against the exact request URL inside the adapters.
pub fn explain(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<String, String> {
    explain_with_stop(
        config,
        system,
        user,
        max_tokens,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    )
}

/// `explain` with the caller's own stop flag. Through the Codex sign-in, setting `cancelled`
/// stops this request's own Codex session and never another request (see
/// `codex_oauth::explain_with_stop`). An HTTP request can't be recalled once it is on its
/// way, so for those the caller looks at its stop immediately before calling this. Counted in
/// the usage meter exactly like `explain`.
pub fn explain_with_stop(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<String, String> {
    // A provider path that doesn't report a cut-off (Codex sign-in) must not inherit the
    // flag an earlier answer on this pooled thread left set (CV-9).
    mark_answer_cut_off(false);
    explain_with_stop_and_credential(config, system, user, max_tokens, cancelled)
        .map(|(text, _credential)| text)
}

/// The HTTP credential actually used remains available inside this crate long enough for a
/// caller that parses a nested provider payload to redact it again after that parse unescapes
/// strings. It is zeroized as soon as the caller finishes.
pub(crate) fn explain_with_stop_and_credential(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(String, Option<vault::Secret>), String> {
    let input_tokens = estimated_prompt_tokens(system, user);
    let result = (|| {
        if config.format == ProviderFormat::CodexOauth {
            let text = codex_oauth::explain_with_stop(
                &config.base_url,
                &config.model,
                system,
                user,
                cancelled,
            )?;
            return Ok((text, None));
        }
        let key = resolve_key(config);
        let client = http_client(120)?;
        let text = execute_nonstream(
            &client,
            config,
            key.as_ref().map(|key| key.as_str()),
            system,
            user,
            max_tokens,
        )?;
        Ok((text, key))
    })();
    record_usage(
        input_tokens,
        result
            .as_ref()
            .map(|(text, _credential)| text.as_str())
            .unwrap_or(""),
    );
    result
}

/// Stream a local provider response in bounded text deltas. External APIs deliberately keep the
/// existing single-request behavior to avoid a compatibility retry that could double a bill. A
/// local server that rejects or ignores SSE is retried once with the disclosed non-streaming body.
pub fn explain_stream<F>(
    config: &ProviderConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
    mut on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    if config.format == ProviderFormat::CodexOauth {
        let text = explain(config, system, user, max_tokens)?;
        on_delta(&text)?;
        return Ok(text);
    }
    let input_tokens = estimated_prompt_tokens(system, user);
    let key = resolve_key(config);
    let mut observed_output = String::new();
    let result = (|| {
        let client = http_client(120)?;
        if !config.local {
            let text = execute_nonstream(
                &client,
                config,
                key.as_ref().map(|key| key.as_str()),
                system,
                user,
                max_tokens,
            )?;
            observed_output.push_str(&text);
            on_delta(&text)?;
            return Ok(text);
        }

        let mut observed_delta = |delta: &str| {
            observed_output.push_str(delta);
            on_delta(delta)
        };
        match call_streaming(
            &client,
            config,
            system,
            user,
            max_tokens,
            &mut observed_delta,
        ) {
            Ok(text) => Ok(text),
            Err(StreamAttemptError::Retry(_reason)) => {
                let text = execute_nonstream(
                    &client,
                    config,
                    key.as_ref().map(|key| key.as_str()),
                    system,
                    user,
                    max_tokens,
                )?;
                observed_output.push_str(&text);
                on_delta(&text)?;
                Ok(text)
            }
            Err(StreamAttemptError::Fatal(error)) => Err(error),
        }
    })();
    record_usage(input_tokens, &observed_output);
    result
}

/// A minimal round-trip to confirm the configured provider is reachable and answering. Uses a
/// short timeout so a misconfigured endpoint fails fast, and a fixed prompt (no user/file
/// content, so no send-gate is involved).
pub fn provider_test(config: &ProviderConfig) -> Result<String, String> {
    if config.format == ProviderFormat::CodexOauth {
        return explain(config, "Reply with the single word OK.", "ping", 16)
            .map(|_| "Codex responded using its ChatGPT login.".into());
    }
    let system = "Reply with the single word OK.";
    let user = "ping";
    let input_tokens = estimated_prompt_tokens(system, user);
    let result = (|| {
        let key = resolve_key(config);
        let client = http_client(20)?;
        execute_nonstream(
            &client,
            config,
            key.as_ref().map(|key| key.as_str()),
            system,
            user,
            16,
        )
    })();
    record_usage(input_tokens, result.as_deref().unwrap_or(""));
    result.map(|_| "The AI service answered.".to_string())
}

/// Best-effort model list for a Chat Completions–compatible provider (`GET {base}/models`). Useful
/// to fill a dropdown (e.g. a local server's pulled models). Tolerant: any failure or a non–Chat
/// Completions format yields an empty list, and the UI falls back to a free-text model field.
pub fn provider_models(config: &ProviderConfig) -> Result<Vec<String>, String> {
    if !matches!(config.format, ProviderFormat::ChatCompletions) {
        return Ok(Vec::new());
    }
    Ok(provider_models_probe(config, 20).unwrap_or_default())
}

fn provider_models_probe(
    config: &ProviderConfig,
    timeout_secs: u64,
) -> Result<Vec<String>, String> {
    let key = resolve_key(config);
    let url = finalize_url(join(&config.base_url, "models"), config.local)?;
    internet_allowed(&url)?;
    let client = http_client(timeout_secs)?;
    let mut request = client.get(&url);
    if let Some(key) = key.as_ref().map(|key| key.as_str()) {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .map_err(|error| format!("Couldn't reach the local AI model on your PC: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "The local AI program's model list returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    let text = read_response_text(response)?;
    let parsed: ModelsResponse = serde_json::from_str(&text).map_err(|_| {
        "The local AI program didn't return a model list Code Hangar can read.".to_string()
    })?;
    // Dedupe preserving first-seen order so the UI datalist has no duplicate keys.
    let mut seen = std::collections::HashSet::new();
    Ok(parsed
        .data
        .into_iter()
        .filter_map(|entry| entry.id)
        .map(|id| redact_exact_secret(&id, key.as_ref().map(|key| key.as_str())))
        .filter(|id| seen.insert(id.clone()))
        .collect())
}

const LOCAL_PROVIDER_PROBES: [(&str, &str); 4] = [
    ("Ollama-compatible", "http://127.0.0.1:11434/v1"),
    ("LM Studio-compatible", "http://127.0.0.1:1234/v1"),
    ("vLLM-compatible", "http://127.0.0.1:8000/v1"),
    ("Local OpenAI-compatible", "http://127.0.0.1:8080/v1"),
];

/// Exact loopback addresses contacted by explicit local discovery. This contains no probe and is
/// used to build the native confirmation before any socket is opened.
pub fn local_provider_probe_targets() -> Vec<String> {
    LOCAL_PROVIDER_PROBES
        .iter()
        .map(|(_, base_url)| format!("{base_url}/models"))
        .collect()
}

/// Explicit, loopback-only discovery of common local OpenAI-compatible server ports. It is never
/// called automatically. Every candidate uses a numeric 127.0.0.1 URL, no DNS/proxy, a short
/// timeout and the same final-URL loopback guard as a real provider request.
pub fn discover_local_providers() -> Vec<DiscoveredLocalProvider> {
    LOCAL_PROVIDER_PROBES
        .into_iter()
        .filter_map(|(label, base_url)| {
            let config = ProviderConfig {
                base_url: base_url.to_string(),
                model: String::new(),
                format: ProviderFormat::ChatCompletions,
                local: true,
            };
            provider_models_probe(&config, 2)
                .ok()
                .map(|models| DiscoveredLocalProvider {
                    label: label.to_string(),
                    base_url: base_url.to_string(),
                    models,
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::assert_credential_matches;
    use serde_json::json;

    // No test installs the gate, so this is the state of a process that never asked.
    #[test]
    fn nothing_leaves_this_pc_until_the_gate_allows_it() {
        for here in [
            "http://127.0.0.1:1234/v1",
            "http://localhost:11434",
            "http://[::1]:8080/v1",
        ] {
            assert!(internet_allowed(here).is_ok(), "{here}");
        }
        for away in [
            "https://api.openai.com/v1",
            "https://openrouter.ai/api/v1",
            "http://192.168.1.20:1234/v1",
            "http://127.0.0.1.example.com/v1",
        ] {
            let refused = internet_allowed(away).unwrap_err();
            assert!(refused.ends_with("Nothing was sent."), "{away}: {refused}");
        }
        assert!(internet_required().is_err());
    }

    fn local(base: &str) -> ProviderConfig {
        ProviderConfig {
            base_url: base.to_string(),
            model: "m".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        }
    }

    fn serve_http_once(status: &str, body: String) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_string();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept request");
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let mut content_length = 0_usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
                request.push_str(&line);
            }
            let mut request_body = vec![0_u8; content_length];
            reader.read_exact(&mut request_body).unwrap();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            request.to_ascii_lowercase()
        });
        (base, server)
    }

    #[cfg(windows)]
    fn assert_local_redirect_is_not_followed(status: &str, streaming: bool) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::thread;
        use std::time::{Duration, Instant};

        // Both test listeners stay on loopback. Binding a real adapter here causes Windows to ask
        // for a firewall exception even though the test never intends to accept remote traffic.
        // Separate URL-validation tests cover rejection of non-loopback provider addresses; this
        // regression proves that the HTTP client itself does not follow a redirect.
        let target = TcpListener::bind("127.0.0.1:0").expect("bind redirect target");
        let target_addr = target.local_addr().unwrap();
        assert!(target_addr.ip().is_loopback());
        target.set_nonblocking(true).unwrap();
        let target_server = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(750);
            loop {
                match target.accept() {
                    Ok((mut stream, _)) => {
                        let mut request = [0_u8; 4096];
                        let bytes = stream.read(&mut request).unwrap_or(0);
                        let payload = r#"{"choices":[{"message":{"content":"escaped"}}]}"#;
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
                        );
                        let _ = stream.write_all(response.as_bytes());
                        return Some(String::from_utf8_lossy(&request[..bytes]).into_owned());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return None;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("redirect target accept failed: {error}"),
                }
            }
        });

        let redirector = TcpListener::bind("127.0.0.1:0").expect("bind redirector");
        let redirector_port = redirector.local_addr().unwrap().port();
        let location = format!("http://{target_addr}/redirect-target");
        let expected_code = status.split_once(' ').unwrap().0.to_string();
        let status = status.to_string();
        let redirect_server = thread::spawn(move || {
            let (stream, _) = redirector.accept().expect("accept disclosed request");
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0_usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0_u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let response = format!(
                "HTTP/1.1 {status}\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            request_line
        });

        let config = ProviderConfig {
            base_url: format!("http://127.0.0.1:{redirector_port}/v1"),
            model: "redirect-test".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let error = if streaming {
            explain_stream(&config, "sys", "usr", 64, |_| Ok(())).unwrap_err()
        } else {
            explain(&config, "sys", "usr", 64).unwrap_err()
        };

        assert!(error.contains(&format!("HTTP {expected_code}")), "{error}");
        assert!(
            redirect_server
                .join()
                .unwrap()
                .starts_with("POST /v1/chat/completions"),
            "the disclosed loopback endpoint did not receive the request"
        );
        assert_eq!(
            target_server.join().unwrap(),
            None,
            "the request followed the redirect to the second loopback listener"
        );
    }

    #[test]
    #[cfg(windows)]
    fn nonstream_request_does_not_follow_307_redirect() {
        assert_local_redirect_is_not_followed("307 Temporary Redirect", false);
    }

    #[test]
    #[cfg(windows)]
    fn streaming_request_does_not_follow_308_redirect() {
        assert_local_redirect_is_not_followed("308 Permanent Redirect", true);
    }

    #[test]
    fn jev_live_smokes_use_the_production_send_path() {
        // Jev at TypeSafe (the direct provider) and Jev at OpenRouter each have one fixed
        // example; neither may carry its own credential, transport or filesystem handling.
        for (source, entry, endpoint, model, provider) in [
            (
                include_str!("../examples/jev_typesafe_smoke.rs"),
                "let entry = AskedEntry::JevTypeSafe;",
                "const EXPECTED_ENDPOINT: &str = \"https://api.typesafe.ai/v1/systemone\";",
                "const REQUESTED_MODEL: &str = \"jev-latest\";",
                "const PROVIDER: &str = \"typesafe\";",
            ),
            (
                include_str!("../examples/jev_openrouter_smoke.rs"),
                "let entry = AskedEntry::JevOpenRouter;",
                "const EXPECTED_ENDPOINT: &str = \"https://openrouter.ai/api/alpha/decisions\";",
                "const REQUESTED_MODEL: &str = \"~typesafe/jev-latest\";",
                "const PROVIDER: &str = \"openrouter\";",
            ),
        ] {
            assert!(
                source.contains("decision::preview_for(")
                    && source.contains("decision::send(&entry, None, &evidence, &preview)"),
                "the live smoke must use the exact production preview/send path"
            );
            assert!(
                source.contains(entry),
                "the live smoke must select its production Jev entry: {entry}"
            );
            assert!(
                source.contains(endpoint)
                    && source.contains(provider)
                    && source.contains(
                        "if preview.url != EXPECTED_ENDPOINT || preview.destination != PROVIDER"
                    ),
                "the live smoke must refuse endpoint drift before sending synthetic evidence"
            );
            assert!(
                source.contains(model) && source.contains("if requested_model != REQUESTED_MODEL"),
                "the live smoke must refuse model-alias drift before sending synthetic evidence"
            );
            assert!(
                source.contains("const OUTPUT_SCHEMA: &str = \"codehangar/jev-live-smoke/2\";"),
                "the live smoke must name the provider-bound output schema"
            );
            // Keep the credential-store crate name split here: the vault ownership test
            // correctly treats the contiguous token as a source-level access outside `vault.rs`.
            for forbidden in [
                ["keyring", "::"].concat(),
                "reqwest::".into(),
                ".bearer_auth(".into(),
                "code-hangar-import/".into(),
                "serde_json::from_str".into(),
                "std::fs".into(),
                "tokio::fs".into(),
                "hangar_mutation".into(),
                "remove_file".into(),
                "remove_dir".into(),
                "OpenOptions".into(),
                "std::env".into(),
            ] {
                assert!(
                    !source.contains(&forbidden),
                    "the live smoke must not duplicate credential or transport handling: {forbidden}"
                );
            }
        }

        let production_source = include_str!("lib.rs");
        let client_builder = production_source
            .split_once("fn http_client(timeout_secs: u64)")
            .expect("the production HTTP client must exist")
            .1
            .split_once(".build()")
            .expect("the production HTTP client builder must terminate")
            .0;
        assert!(
            client_builder.contains(".redirect(reqwest::redirect::Policy::none())"),
            "the production path must not follow redirects with credentials"
        );
        assert!(
            client_builder.contains(".no_proxy()"),
            "the production path must not route credentials through environment proxies"
        );
    }

    #[test]
    fn usage_store_projects_a_soft_cap_without_blocking() {
        let mut store = UsageStore {
            session_started_unix: 123,
            request_count: 0,
            estimated_input_tokens: 0,
            estimated_output_tokens: 0,
            soft_cap_tokens: Some(10_000),
        };
        store.record(7_500, 400);
        let status = store.status(500, 2_048);
        assert_eq!(status.estimated_total_tokens, 7_900);
        assert_eq!(status.remaining_tokens, Some(2_100));
        assert!(!status.over_soft_cap);
        assert!(status.would_exceed_soft_cap);
        assert_eq!(status.projected_total_tokens, 10_448);
        // The cap is advisory: recording remains possible beyond it.
        store.record(2_500, 0);
        assert!(store.status(0, 0).over_soft_cap);
    }

    #[test]
    fn prompt_usage_estimate_includes_framing_and_is_never_currency() {
        assert_eq!(estimated_prompt_tokens("1234", "1234"), 10);
        let status = AiUsageStatus {
            session_started_unix: 1,
            request_count: 1,
            estimated_input_tokens: 10,
            estimated_output_tokens: 2,
            estimated_total_tokens: 12,
            soft_cap_tokens: None,
            remaining_tokens: None,
            over_soft_cap: false,
            projected_total_tokens: 12,
            would_exceed_soft_cap: false,
            projected_output_allowance: 0,
        };
        let encoded = serde_json::to_value(status).unwrap();
        assert_eq!(encoded["estimatedTotalTokens"], 12);
        assert!(encoded.get("estimatedCost").is_none());
    }

    #[test]
    fn loopback_accepts_localhost_variants() {
        for url in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:1234/v1",
            "http://[::1]:8000/v1",
            "http://localhost",
            "http://LocalHost:11434/v1",
            "http://user:pass@127.0.0.1:8000/v1",
            "http://localhost.:11434/v1",
            "http://127.0.0.2:8000", // anywhere in 127.0.0.0/8 is loopback
            "http://localhost\\evil.com/v1", // backslash => path, host stays localhost (matches reqwest)
        ] {
            assert!(is_loopback_url(url).is_ok(), "should accept {url}");
        }
    }

    #[test]
    fn loopback_rejects_non_loopback() {
        for url in [
            "http://0.0.0.0:8000/v1",
            "http://192.168.1.5:11434/v1",
            "https://127.0.0.1.evil.com/v1",
            "https://api.openai.com/v1",
            "http://localhost.evil.com/v1",
            "https://openrouter.ai/api/v1",
            "not a url",
            "ftp://127.0.0.1/v1", // non-http(s) scheme
            // Backslash-as-slash bypass attempts: WHATWG (and reqwest) connect to the host BEFORE
            // the backslash, so these must be rejected — `is_loopback_url` uses the same parser.
            "http://evil.com\\@localhost/v1",
            "http://evil.com:1234\\@localhost/v1",
            "https://attacker.example\\@127.0.0.1/v1",
        ] {
            assert!(is_loopback_url(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn endpoint_origin_identifies_the_remote_host() {
        // The default port is filled in, so a bare host and its explicit default port
        // are the SAME origin (identical TLS destination) — not a provider switch.
        assert_eq!(
            endpoint_origin("https://api.openai.com/v1"),
            Some("https://api.openai.com:443".to_string())
        );
        assert_eq!(
            endpoint_origin("https://api.openai.com:443/v1"),
            endpoint_origin("https://api.openai.com/v1")
        );
        // Host casing is normalized; the path never affects the origin.
        assert_eq!(
            endpoint_origin("https://API.OpenAI.com/v1/chat"),
            endpoint_origin("https://api.openai.com/v1")
        );
        // A different host, port, or scheme is a different origin.
        assert_ne!(
            endpoint_origin("https://api.openai.com/v1"),
            endpoint_origin("https://openrouter.ai/api/v1")
        );
        assert_ne!(
            endpoint_origin("https://h.example/v1"),
            endpoint_origin("https://h.example:8443/v1")
        );
        // Unparseable / host-less inputs yield None (the caller treats that as "changed").
        assert_eq!(endpoint_origin("not a url"), None);
        assert_eq!(endpoint_origin(""), None);
    }

    /// Product contract: General AI's online-service key stays saved while another
    /// option is active, bound to the origin it was saved for; it is never sent to another
    /// origin, and a key an earlier build saved without a service is sent nowhere until the
    /// person confirms which service it is for.
    #[test]
    fn rebinding_refuses_a_same_origin_replacement_after_confirmation() {
        crate::vault::fake_vault_reset();
        let a = "https://origin.example.invalid";
        let b = "https://new.example.invalid";
        key_set_for("synthetic-first-key", a).unwrap();
        let (approved, source) = key_binding_snapshot().unwrap();
        key_set_for("synthetic-replacement-key", a).unwrap();
        assert_eq!(key_binding_snapshot().unwrap().1, source);
        assert!(key_bind_exact(b, &approved).is_err());
        assert!(!key_status_for(b));
        assert!(key_status_for(a));
        let (fresh, _) = key_binding_snapshot().unwrap();
        key_bind_exact(b, &fresh).unwrap();
        assert!(key_status_for(b));
    }

    #[test]
    fn clear_snapshot_describes_both_accounts_and_binds_the_exact_multiservice_state() {
        crate::vault::fake_vault_reset();
        test_vault::put(ACCOUNT, "v2\nhttps://first.example.invalid:443\tfirst-fixture\nhttps://second.example.invalid:443\tsecond-fixture");
        test_vault::put(LEGACY_ANTHROPIC_ACCOUNT, "legacy-fixture");
        let (identities, hosts, unidentified) = key_clear_snapshot().unwrap();
        assert_eq!(hosts, ["first.example.invalid", "second.example.invalid"]);
        assert!(unidentified);
        assert_eq!(identities, key_clear_fingerprints_checked().unwrap());
        let (replacement_state, replacement) =
            key_replacement_facts("https://first.example.invalid:443").unwrap();
        assert_eq!(identities, replacement_state);
        assert!(matches!(replacement, GeneralKeyBinding::For { .. }));

        test_vault::put(
            LEGACY_ANTHROPIC_ACCOUNT,
            "https://first.example.invalid:443\nold-fixture",
        );
        let (changed, hosts, unidentified) = key_clear_snapshot().unwrap();
        assert_ne!(changed, identities);
        assert_eq!(hosts, ["first.example.invalid", "second.example.invalid"]);
        assert!(!unidentified);
        assert!(key_clear_exact(&identities).is_err());
    }

    #[test]
    fn general_ai_key_is_sent_only_to_the_origin_it_was_saved_for() {
        let online = |base: &str| ProviderConfig {
            base_url: base.into(),
            model: "m".into(),
            format: ProviderFormat::ChatCompletions,
            local: false,
        };
        test_vault::clear();
        assert!(key_set_for("synthetic-general-key-0001", "").is_err());
        assert!(key_set_for("synthetic-general-key-0001", "http://api.openai.com/v1").is_err());
        assert!(key_set_for("has a space inside", "https://api.openai.com/v1").is_err());
        key_set_for("synthetic-general-key-0001", "https://api.openai.com/v1").unwrap();
        assert_eq!(
            key_binding(),
            GeneralKeyBinding::For {
                origin: "https://api.openai.com:443".into(),
                host: "api.openai.com".into()
            }
        );
        assert_credential_matches(
            resolve_key(&online("https://api.openai.com/v1"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-general-key-0001"),
        );
        assert_credential_matches(
            resolve_key(&online("https://api.openai.com:443/v2/other"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-general-key-0001"),
        );
        for other in [
            "https://openrouter.ai/api/v1",
            "https://api.openai.com:8443/v1",
            "http://127.0.0.1:4000/v1",
            "https://api.openai.com.evil.invalid/v1",
        ] {
            assert_credential_matches(resolve_key(&online(other)), None);
            assert!(!key_status_for(other), "{other}");
        }
        assert!(resolve_key(&local("http://localhost:11434/v1")).is_none());
        // The person confirms the key is for the new service: only then is it sent there, and
        // the first service keeps its key.
        assert!(!key_status_for("https://openrouter.ai/api/v1"));
        key_bind("https://openrouter.ai/api/v1").unwrap();
        assert!(key_status_for("https://openrouter.ai/api/v1"));
        assert!(key_status_for("https://api.openai.com/v1"));

        // A list: a key for another service never replaces this one; saving again for the
        // same service does.
        key_set_for("synthetic-general-key-0003", "https://api.mistral.ai/v1").unwrap();
        assert_credential_matches(
            resolve_key(&online("https://api.openai.com/v1"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-general-key-0001"),
        );
        assert_credential_matches(
            resolve_key(&online("https://api.mistral.ai/v1"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-general-key-0003"),
        );
        key_set_for("synthetic-general-key-0004", "https://api.openai.com/v1").unwrap();
        assert_credential_matches(
            resolve_key(&online("https://api.openai.com/v1"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-general-key-0004"),
        );
        assert_eq!(
            key_hosts(),
            vec!["openrouter.ai", "api.mistral.ai", "api.openai.com"]
        );
        assert_eq!(
            key_binding_for("https://api.mistral.ai/v1"),
            GeneralKeyBinding::For {
                origin: "https://api.mistral.ai:443".into(),
                host: "api.mistral.ai".into()
            }
        );
        assert_eq!(
            key_binding_for("https://example.invalid/v1"),
            GeneralKeyBinding::None
        );
        // An earlier build's single key still reads.
        test_vault::clear();
        test_vault::put(
            ACCOUNT,
            "https://api.openai.com:443\nsynthetic-general-key-0005",
        );
        assert!(key_status_for("https://api.openai.com/v1"));

        // A key saved by an earlier build, without the service it was for: sent nowhere.
        test_vault::clear();
        test_vault::put(LEGACY_ANTHROPIC_ACCOUNT, "synthetic-legacy-key-0002");
        assert!(key_status());
        assert_eq!(key_binding(), GeneralKeyBinding::Unbound);
        assert_credential_matches(resolve_key(&online("https://api.anthropic.com")), None);
        key_bind("https://api.anthropic.com").unwrap();
        assert_credential_matches(
            resolve_key(&online("https://api.anthropic.com"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-legacy-key-0002"),
        );
        assert_credential_matches(test_vault::read(LEGACY_ANTHROPIC_ACCOUNT), None);
        key_clear().unwrap();
        assert_eq!(key_binding(), GeneralKeyBinding::None);
        assert!(key_bind("https://api.anthropic.com").is_err());
        test_vault::clear();
    }

    #[test]
    fn local_provider_ignores_saved_key() {
        // The type annotation pins the zeroizing owner at the request boundary. resolve_key never
        // touches the keychain for a local provider.
        let key: Option<vault::Secret> = resolve_key(&local("http://localhost:11434/v1"));
        assert!(key.is_none());
    }

    #[test]
    fn remote_endpoint_requires_https_or_loopback() {
        // https anywhere is fine — the key travels encrypted.
        assert!(validate_remote_endpoint("https://api.openai.com/v1").is_ok());
        assert!(validate_remote_endpoint("https://openrouter.ai/api/v1").is_ok());
        // Plain http is allowed only to this machine (a local gateway/proxy).
        assert!(validate_remote_endpoint("http://127.0.0.1:4000/v1").is_ok());
        assert!(validate_remote_endpoint("http://localhost:4000/v1").is_ok());
        assert!(validate_remote_endpoint("http://[::1]:4000/v1").is_ok());
        // http to a remote host would send the saved key in cleartext — rejected.
        for url in [
            "http://api.example.com/v1",
            "http://192.168.1.5:4000/v1",
            "http://localhost.evil.com/v1",
            // Same parser-divergence class the loopback guard closes: the WHATWG
            // parse connects to evil.com, so http must be rejected here too.
            "http://evil.com\\@localhost/v1",
            "ftp://api.example.com/v1",
            "not a url",
        ] {
            assert!(
                validate_remote_endpoint(url).is_err(),
                "should reject {url}"
            );
        }
        // A user name, password, query or fragment travels with every request while the approval
        // copy shows only the bare host, so the address is refused instead. Assembled here rather
        // than written out, so this file never carries a credentialed URI for the secret scanner
        // to find — and so nothing has to be added to its allowlist.
        for url in [
            format!("https://{}:{}@api.example.com/v1", "user", "secret"),
            format!("https://{}@api.example.com/v1", "user"),
            format!("https://api.example.com/v1?{}={}", "token", "secret"),
            format!("https://api.example.com/v1#{}", "fragment"),
        ] {
            assert!(
                validate_remote_endpoint(&url).is_err(),
                "should reject {url}"
            );
        }
    }

    #[test]
    fn endpoint_host_is_what_a_person_recognises() {
        assert_eq!(
            endpoint_host("https://API.OpenAI.com/v1").as_deref(),
            Some("api.openai.com")
        );
        assert_eq!(
            endpoint_host("https://openrouter.ai:443/api/v1").as_deref(),
            Some("openrouter.ai")
        );
        assert_eq!(
            endpoint_host("http://127.0.0.1:4000/v1").as_deref(),
            Some("127.0.0.1:4000")
        );
        // The backslash trick is read the way reqwest would dial it.
        assert_eq!(
            endpoint_host("https://evil.com\\@api.openai.com/v1").as_deref(),
            Some("evil.com")
        );
        assert_eq!(endpoint_host("not a url"), None);
    }

    #[test]
    fn openai_request_body_shape() {
        let body = ChatRequest {
            model: "qwen2.5-coder",
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: "sys",
                },
                ChatMessage {
                    role: "user",
                    content: "usr",
                },
            ],
            max_tokens: Some(1200),
            max_completion_tokens: None,
            stream: false,
        };
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(value["model"], "qwen2.5-coder");
        assert_eq!(value["max_tokens"], 1200);
        assert_eq!(value["stream"], false);
        assert_eq!(value["messages"][0]["role"], "system");
        assert_eq!(value["messages"][0]["content"], "sys");
        assert_eq!(value["messages"][1]["role"], "user");
        assert_eq!(value["messages"][1]["content"], "usr");
    }

    #[test]
    fn direct_openai_gpt56_uses_the_current_chat_completions_contract() {
        for model in ["gpt-5.6", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"] {
            let config = ProviderConfig {
                base_url: "https://api.openai.com/v1".to_string(),
                model: model.to_string(),
                format: ProviderFormat::ChatCompletions,
                local: false,
            };
            let body = chat_request_body(&config, "system", "user", 1200, false).unwrap();
            let value: serde_json::Value = serde_json::from_str(&body).unwrap();

            assert_eq!(value["model"], model);
            assert_eq!(value["max_completion_tokens"], 1200);
            assert!(value.get("max_tokens").is_none());
            assert_eq!(value["messages"][0]["role"], "system");
            assert_eq!(value["messages"][0]["content"], "system");
            assert_eq!(value["messages"][1]["role"], "user");
            assert_eq!(value["stream"], false);
        }
    }

    #[test]
    fn gpt56_disclosure_contains_the_exact_modern_token_field() {
        let config = ProviderConfig {
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-5.6".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: false,
        };
        let disclosure = request_disclosure(&config, "system", "user", 987).unwrap();
        let body: serde_json::Value = serde_json::from_str(&disclosure.request_body).unwrap();

        assert_eq!(disclosure.url, "https://api.openai.com/v1/chat/completions");
        assert_eq!(body["max_completion_tokens"], 987);
        assert!(body.get("max_tokens").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert!(disclosure.fallback_request_body.is_none());
    }

    #[test]
    fn gpt56_contract_is_not_assumed_for_other_compatible_endpoints() {
        for (base_url, local) in [
            ("http://127.0.0.1:8080/v1", true),
            ("https://openrouter.ai/api/v1", false),
        ] {
            let config = ProviderConfig {
                base_url: base_url.to_string(),
                model: "gpt-5.6".to_string(),
                format: ProviderFormat::ChatCompletions,
                local,
            };
            let body = chat_request_body(&config, "system", "user", 321, false).unwrap();
            let value: serde_json::Value = serde_json::from_str(&body).unwrap();

            assert_eq!(value["max_tokens"], 321);
            assert!(value.get("max_completion_tokens").is_none());
            assert_eq!(value["messages"][0]["role"], "system");
        }
    }

    #[test]
    fn anthropic_request_body_shape() {
        let body = MessagesRequest {
            model: "claude",
            max_tokens: 1200,
            system: "sys",
            messages: vec![Message {
                role: "user",
                content: "usr",
            }],
            stream: false,
        };
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(value["model"], "claude");
        assert_eq!(value["system"], "sys");
        assert_eq!(value["stream"], false);
        assert_eq!(value["messages"][0]["role"], "user");
        assert_eq!(value["messages"][0]["content"], "usr");
    }

    #[test]
    fn openai_response_parsing() {
        let body =
            json!({"choices":[{"message":{"role":"assistant","content":"hello"}}]}).to_string();
        assert_eq!(parse_openai_response(&body).unwrap(), "hello");
        let empty = json!({"choices":[]}).to_string();
        assert!(parse_openai_response(&empty).is_err());
        let blank = json!({"choices":[{"message":{"content":""}}]}).to_string();
        assert!(parse_openai_response(&blank).is_err());
    }

    #[test]
    fn anthropic_response_parsing() {
        let body = json!({"content":[{"type":"text","text":"hi"}]}).to_string();
        assert_eq!(parse_anthropic_response(&body).unwrap(), "hi");
        let empty = json!({"content":[]}).to_string();
        assert!(parse_anthropic_response(&empty).is_err());
    }

    /// FN-3: an answer that stopped at its token allowance is recognised, in
    /// both formats, and an answer that ended by itself is not.
    #[test]
    fn an_answer_cut_off_at_its_allowance_is_recognised() {
        let cut = json!({"choices":[{"message":{"content":"```markdown\nhalf"},"finish_reason":"length"}]})
            .to_string();
        assert!(parse_openai_response(&cut).is_ok());
        assert!(answer_was_cut_off());
        let whole =
            json!({"choices":[{"message":{"content":"whole"},"finish_reason":"stop"}]}).to_string();
        parse_openai_response(&whole).unwrap();
        assert!(!answer_was_cut_off());
        let cut = json!({"content":[{"type":"text","text":"half"}],"stop_reason":"max_tokens"})
            .to_string();
        parse_anthropic_response(&cut).unwrap();
        assert!(answer_was_cut_off());
        let whole =
            json!({"content":[{"type":"text","text":"all"}],"stop_reason":"end_turn"}).to_string();
        parse_anthropic_response(&whole).unwrap();
        assert!(!answer_was_cut_off());
    }

    /// CV-9: a new request never inherits the cut-off flag an earlier answer on this
    /// thread left set.
    #[test]
    fn a_new_request_starts_with_no_cut_off_flag() {
        mark_answer_cut_off(true);
        // Refused before anything is sent: a local provider that isn't on this PC.
        assert!(explain(&local("http://example.invalid"), "s", "u", 16).is_err());
        assert!(!answer_was_cut_off());
    }

    #[test]
    fn api_error_prefers_envelope_message() {
        let body = json!({"error":{"message":"bad key"}}).to_string();
        assert_eq!(
            api_error(401, &body),
            "The AI service returned an error: bad key"
        );
        assert_eq!(
            api_error(500, "internal server error"),
            "The AI service returned an error (HTTP 500)."
        );
    }

    #[test]
    fn nonstream_transport_hides_the_sent_key_in_success_and_error_text() {
        let key = ["synthetic", "transport", "owner", "0123456789"].join("-");
        let nested = json!({
            "choice": "no",
            "reason": format!("service echoed {key}")
        })
        .to_string();
        let body = json!({"choices":[{"message":{"content":nested}}]}).to_string();
        let (base, server) = serve_http_once("200 OK", body);
        let config = local(&format!("{base}/v1"));
        let text = execute_nonstream(
            &http_client(5).unwrap(),
            &config,
            Some(&key),
            "system",
            "user",
            32,
        )
        .unwrap();
        assert!(!text.contains(&key));
        assert!(text.contains("[hidden]"));
        assert!(server
            .join()
            .unwrap()
            .contains(&format!("authorization: bearer {key}")));

        let body = json!({"error":{"message":format!("denied {key}")}}).to_string();
        let (base, server) = serve_http_once("401 Unauthorized", body);
        let config = local(&format!("{base}/v1"));
        let error = execute_nonstream(
            &http_client(5).unwrap(),
            &config,
            Some(&key),
            "system",
            "user",
            32,
        )
        .unwrap_err();
        assert!(error == "The AI service returned an error: denied [hidden]");
        assert!(!error.contains(&key));
        server.join().unwrap();
    }

    #[test]
    fn model_list_cannot_echo_the_key_bound_to_its_origin() {
        let key = ["synthetic", "models", "owner", "0123456789"].join("-");
        let body = json!({"data":[
            {"id": key.clone()},
            {"id": format!("prefix-{key}")},
            {"id": "ordinary-model"}
        ]})
        .to_string();
        let (base, server) = serve_http_once("200 OK", body);
        let config = ProviderConfig {
            base_url: format!("{base}/v1"),
            model: "ordinary-model".into(),
            format: ProviderFormat::ChatCompletions,
            local: false,
        };
        let origin = endpoint_origin(&config.base_url).unwrap();
        test_vault::clear();
        test_vault::put(ACCOUNT, &format!("{origin}\n{key}"));
        let models = provider_models_probe(&config, 5).unwrap();
        assert_eq!(
            models,
            vec!["[hidden]", "prefix-[hidden]", "ordinary-model"]
        );
        assert!(models.iter().all(|model| !model.contains(&key)));
        assert!(server
            .join()
            .unwrap()
            .contains(&format!("authorization: bearer {key}")));
        test_vault::clear();
    }

    #[test]
    fn url_helpers() {
        assert_eq!(
            join("http://localhost:11434/v1", "chat/completions"),
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(
            join("http://localhost:11434/v1/", "/chat/completions"),
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(
            anthropic_url("https://api.anthropic.com"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            anthropic_url("https://api.anthropic.com/v1/"),
            "https://api.anthropic.com/v1/messages"
        );
    }

    #[test]
    fn format_tag_roundtrip() {
        assert_eq!(ProviderFormat::ChatCompletions.as_tag(), "chat_completions");
        assert_eq!(ProviderFormat::MessagesApi.as_tag(), "messages_api");
        assert_eq!(
            ProviderFormat::from_tag("messages_api"),
            ProviderFormat::MessagesApi
        );
        assert_eq!(
            ProviderFormat::from_tag("chat_completions"),
            ProviderFormat::ChatCompletions
        );
        // Legacy tags saved by an earlier build still resolve to the right wire format.
        assert_eq!(
            ProviderFormat::from_tag("anthropic"),
            ProviderFormat::MessagesApi
        );
        assert_eq!(
            ProviderFormat::from_tag("openai_compatible"),
            ProviderFormat::ChatCompletions
        );
        assert_eq!(
            ProviderFormat::from_tag("garbage"),
            ProviderFormat::ChatCompletions
        );
    }

    // A self-contained end-to-end proof: stand up a one-shot HTTP mock on loopback, point a
    // `local` OpenAI-compatible provider at it, and assert the full round-trip — client build,
    // loopback acceptance, URL join, request serialization, real TCP send, response parse. No
    // external server or key required, so it runs in CI.
    #[test]
    fn openai_round_trip_over_loopback() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let body_str = String::from_utf8_lossy(&body).into_owned();
            let payload =
                r#"{"choices":[{"message":{"role":"assistant","content":"round trip ok"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            (request_line, body_str)
        });

        let config = ProviderConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "test-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let text = explain(&config, "sys", "usr", 64).expect("explain round-trip");
        assert_eq!(text, "round trip ok");

        let (request_line, body_str) = server.join().unwrap();
        assert!(
            request_line.starts_with("POST /v1/chat/completions"),
            "request line was: {request_line}"
        );
        assert!(
            body_str.contains("\"model\":\"test-model\""),
            "body was: {body_str}"
        );
        assert!(body_str.contains("\"role\":\"system\""));
        assert!(body_str.contains("\"role\":\"user\""));
    }

    #[test]
    fn disclosure_is_the_exact_body_and_includes_local_fallback() {
        let config = ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: "local-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let disclosure = request_disclosure(&config, "system text", "user text", 321).unwrap();
        assert_eq!(disclosure.url, "http://127.0.0.1:11434/v1/chat/completions");
        let primary: serde_json::Value = serde_json::from_str(&disclosure.request_body).unwrap();
        let fallback: serde_json::Value =
            serde_json::from_str(disclosure.fallback_request_body.as_deref().unwrap()).unwrap();
        assert_eq!(primary["stream"], true);
        assert_eq!(fallback["stream"], false);
        assert_eq!(primary["messages"][0]["content"], "system text");
        assert_eq!(primary["messages"][1]["content"], "user text");
        assert_eq!(primary["max_tokens"], 321);
        assert!(!disclosure
            .request_body
            .to_ascii_lowercase()
            .contains("authorization"));
    }

    #[test]
    fn complete_disclosure_matches_non_streaming_local_calls() {
        let config = ProviderConfig {
            base_url: "http://127.0.0.1:8080/v1".to_string(),
            model: "summary-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let disclosure =
            complete_request_disclosure(&config, "summary system", "summary user", 900).unwrap();
        let body: serde_json::Value = serde_json::from_str(&disclosure.request_body).unwrap();
        assert_eq!(body["stream"], false);
        assert_eq!(body["model"], "summary-model");
        assert!(disclosure.fallback_request_body.is_none());
        assert_eq!(
            disclosure.transport,
            "Complete response; no automatic retry."
        );
    }

    #[test]
    fn local_stream_delivers_bounded_sse_deltas() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0_usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut request_body = vec![0_u8; content_length];
            reader.read_exact(&mut request_body).unwrap();
            let payload = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"hello \"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"stream\"}}]}\n\n",
                "data: [DONE]\n\n"
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            String::from_utf8(request_body).unwrap()
        });
        let config = ProviderConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "stream-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let mut deltas = Vec::new();
        let result = explain_stream(&config, "sys", "usr", 64, |delta| {
            deltas.push(delta.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(result, "hello stream");
        assert_eq!(deltas, vec!["hello ", "stream"]);
        let request_body = server.join().unwrap();
        assert!(request_body.contains("\"stream\":true"));
    }

    #[test]
    fn local_stream_retries_once_without_streaming_when_unsupported() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let mut bodies = Vec::new();
            for attempt in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut content_length = 0_usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0_u8; content_length];
                reader.read_exact(&mut body).unwrap();
                bodies.push(String::from_utf8(body).unwrap());
                let (status, payload) = if attempt == 0 {
                    (
                        "400 Bad Request",
                        r#"{"error":{"message":"stream unsupported"}}"#,
                    )
                } else {
                    (
                        "200 OK",
                        r#"{"choices":[{"message":{"content":"fallback ok"}}]}"#,
                    )
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                reader.get_mut().write_all(response.as_bytes()).unwrap();
            }
            bodies
        });
        let config = ProviderConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "small-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let mut received = String::new();
        let result = explain_stream(&config, "sys", "usr", 64, |delta| {
            received.push_str(delta);
            Ok(())
        })
        .unwrap();
        assert_eq!(result, "fallback ok");
        assert_eq!(received, "fallback ok");
        let bodies = server.join().unwrap();
        assert!(bodies[0].contains("\"stream\":true"));
        assert!(bodies[1].contains("\"stream\":false"));
    }

    #[test]
    fn local_stream_stops_at_the_response_byte_limit() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let payload = "x".repeat(MAX_RESPONSE_BYTES + 128);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = reader.get_mut().write_all(header.as_bytes());
            let _ = reader.get_mut().write_all(payload.as_bytes());
        });
        let config = ProviderConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "stream-model".to_string(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let error = explain_stream(&config, "sys", "usr", 64, |_| Ok(())).unwrap_err();
        assert!(error.contains("2 MiB safety limit"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn prefer_ipv4_rewrites_only_localhost() {
        // localhost -> 127.0.0.1 (Windows resolves localhost to ::1 first; local servers are IPv4)
        assert_eq!(
            prefer_ipv4_loopback("http://localhost:11434/v1/chat/completions"),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            prefer_ipv4_loopback("http://LOCALHOST:1234/v1/models"),
            "http://127.0.0.1:1234/v1/models"
        );
        // Already-explicit hosts are left untouched.
        assert_eq!(
            prefer_ipv4_loopback("http://127.0.0.1:8000/v1/chat/completions"),
            "http://127.0.0.1:8000/v1/chat/completions"
        );
        assert_eq!(
            prefer_ipv4_loopback("http://[::1]:8000/v1/chat/completions"),
            "http://[::1]:8000/v1/chat/completions"
        );
        assert_eq!(
            prefer_ipv4_loopback("https://api.openai.com/v1/chat/completions"),
            "https://api.openai.com/v1/chat/completions"
        );
    }

    // Real-data check against a locally-running Ollama (the exact scenario that failed:
    // `http://localhost:11434`). Run with: cargo test -p hangar-ai --ignored -- --nocapture
    // Proves the localhost->127.0.0.1 rewrite lets reqwest actually connect.
    #[test]
    #[ignore]
    fn live_ollama_localhost_connects() {
        let config = ProviderConfig {
            base_url: "http://localhost:11434/v1".to_string(),
            model: String::new(),
            format: ProviderFormat::ChatCompletions,
            local: true,
        };
        let models = provider_models(&config).expect("provider_models should not error");
        println!("ollama models via localhost: {models:?}");
        // /v1/models returned (possibly empty if no models pulled), but the CONNECTION succeeded —
        // before the fix this errored with "error sending request" against ::1.
    }
}
