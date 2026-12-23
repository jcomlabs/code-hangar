#![cfg_attr(not(feature = "agent_automation"), allow(dead_code))]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::sync::Arc;

pub const PROTOCOL_VERSION: &str = "codehangar-agent/2";
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_REQUEST_ID_BYTES: usize = 128;
pub const MAX_TOKEN_BYTES: usize = 512;
pub const MAX_ERROR_BYTES: usize = 8 * 1024;
/// Most concurrently-served local pipe clients. There is realistically a single
/// legitimate peer; capping live clients stops a malicious same-user process from
/// flooding the accept loop with connections and exhausting threads/memory (each
/// client thread reserves a `MAX_REQUEST_BYTES` buffer). Excess connections are
/// refused immediately rather than queued.
pub const MAX_LIVE_PIPE_CLIENTS: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentMethod {
    Status,
    /// Return the authenticated app identity and its effective grants. This is
    /// deliberately separate from `Status`, which remains a broker-liveness
    /// probe and may be available before authentication.
    WhoAmI,
    /// Verify one high-entropy revocation receipt against the
    /// server-owned request, inspection, authority epoch, read grants and audit.
    /// This guest method returns only fixed booleans and never agent metadata.
    CliRevocationVerify,
    /// Return only the methods the authenticated app may currently call, with
    /// their execution class (`direct`, `queued`, or `human_only`). The server
    /// computes this list from current policy; the client cannot assert it.
    Capabilities,
    /// Deterministically inspect one cleanup target and mint a short-lived,
    /// opaque capability bound to the current evidence. This never mutates.
    CleanupInspect,
    /// Consume an inspection capability to enqueue a request for human review.
    /// This never executes a mutation and never substitutes for native approval.
    CleanupRequestReview,
    AgentProjectContext,
    AgentReadBody,
    AgentPlanBuild,
    DeepHistorySearch,
    /// List the comments attached to one exact `projectId` + `nodeId`
    /// membership. Read-only; needs the `comments_read` scope and that project
    /// grant. Shared-node comments from other projects are not returned.
    CommentsList,
    /// Add a comment authored by the connected AI app itself. The server assigns
    /// the author/source from the authenticated agent (never client-supplied), so
    /// an app can never spoof a human ("user") record. Needs the `comments_write`
    /// scope, the exact `projectId` + `nodeId` membership, and the global
    /// AI-write toggle.
    CommentsAdd,
    /// Edit a comment the connected AI app authored itself. The human/AI boundary
    /// (`guard_comment_actor`) refuses any edit of a human or another agent's
    /// comment. Needs the `comments_write` scope, project membership, and the
    /// global AI-write toggle.
    CommentsEdit,
    /// REQUEST that a human comment be edited or deleted on the app's behalf. The
    /// agent never performs this; it files a pending request that the user must
    /// approve in Code Hangar (which then acts AS the user, with an optional
    /// backup). Available only under the default-off "total control" tier.
    RequestCommentChange,
    // ---- Discovery surface: pre-cooked, read-only, body-free functions so an app
    // can learn a project's main functionalities. Each is scope- AND project-gated
    // in hangar-api; nothing here exposes file/session contents.
    /// List the projects this app is scoped to (id, name, path, app badge, scan
    /// state) — server-side intersected with the agent's grants, never the full
    /// inventory. Needs `read_structure`.
    ListCatalog,
    /// List a project's curated context files (names/paths only, no bodies). Needs
    /// `read_structure` + project membership.
    ListContextFiles,
    /// Page through a project's navigation tree (folders/files, sizes, flags — no
    /// bodies). Needs `read_structure` + project membership.
    ListProjectNav,
    /// Explain what a folder is (role, signals). Needs `read_structure`; the handler
    /// resolves the folder's project and enforces membership before returning.
    ExplainFolder,
    /// The dependency-graph map for a project (nodes + edges + issues, no bodies).
    /// Needs `read_graph` + project membership.
    GetProjectGraph,
    /// A node's incoming/outgoing relationships in an explicit project membership
    /// (`projectId` + `nodeId`; cross-project edges are dropped). Needs `read_graph`
    /// + the exact project grant.
    NodeRelationships,
    /// Candidate orphan assets within a project. Needs `read_graph` + membership.
    ListOrphanAssets,
    /// Whether a node looks orphaned (and why) in an explicit project membership.
    /// Needs `read_graph` + the exact project grant.
    NodeOrphanStatus,
    /// Likely-duplicate file groups within a project; member rows from un-granted
    /// projects are dropped. Needs `read_graph` + project membership.
    ListDuplicateCandidates,
    /// Full-hash confirmation of a node's duplicate group; member rows from
    /// un-granted projects are dropped. Needs `read_graph` + project membership.
    ConfirmDuplicateGroup,
    /// A project's Git metadata (branch, head, origin — no working-tree contents).
    /// Needs `read_structure` + project membership.
    ProjectGitStatus,
    /// The AI-app adapters Code Hangar understands (static capability metadata, not
    /// user data). Needs `read_structure`.
    ListAdapters,
    /// List the CALLING app's OWN queued/approved/denied requests (id, method,
    /// status, created_at, resolved_at). Read-only and strictly own-app-scoped: it
    /// NEVER returns another app's requests or any other app's data. Needs a base
    /// read scope (`read_structure`) so the total-control request loop is observable
    /// — an app can finally see what became of a request it filed. Not a write (it
    /// only SELECTs), so the read-only panic switch lets it through.
    ListMyRequests,
    // ---- Total-control request kinds. Each only FILES a pending request (under the
    // default-off total-control tier); a human approves and the app performs it AS the
    // user via the mutation executors. The agent never executes. Targets outside the
    // agent's grants are allowed but flagged cross-scope for an extra approval step.
    /// Request a per-file read grant for a node the agent lacks the standing
    /// `read_body` scope for. Approval mints a short-lived per-node grant; no mutation.
    RequestReadBody,
    /// Retired wire value kept so an older protocol-v2 client receives an
    /// explicit refusal instead of an ambiguous deserialization failure. It may
    /// never create a new request. Cleanup filings use `CleanupInspect` followed
    /// by `CleanupRequestReview`.
    RequestBackupProtected,
    /// Retired wire value kept only for a stable, fail-closed response to older
    /// clients. It may never create a new request.
    RequestMoveToHolding,
    /// Retired wire value kept only for a stable, fail-closed response to older
    /// clients. AI tools cannot file a permanent-removal request.
    RequestPermanentDelete,
    // `request_key_save` (an app sending an AI key) is retired and no longer a method: a
    // request naming it fails to decode. An app asks the person to type
    // a key instead (`request_key_entry`, an app action).
    // ---- Requests from AI apps (docs/ai-apps-reference.md). Each only FILES a request;
    // the person confirms it (in the AI app's own form for adding a folder or a backup,
    // otherwise a Windows question or the request list) and the running desktop app does
    // it as the person, through the same executors and checks as the app's own buttons.
    // Destinations always come from the person's Settings, never from the request.
    /// Add a folder to the projects and scan it. `{ "path": "C:\\..." }`. On approval the
    /// new project is also granted to the asking app.
    RequestAddFolder,
    /// Back up a project's files, or a folder's, into the person's AI backup folder.
    /// `{ "nodeId": n }`.
    RequestBackupFiles,
    /// Back up, then move a project's files, or a folder's, to the person's AI recovery
    /// folder. `{ "nodeId": n }`.
    RequestMoveToRecovery,
    /// Delete files: `{ "nodeId": n, "way": "backup_then_delete" | "recycle_bin" |
    /// "delete_permanently" }`. Private, shared and in-use files always stay.
    RequestDeleteFiles,
    /// Read the person's AI request settings: the backup and recovery folders for AI
    /// requests and how moves and deletes are confirmed. Read-only.
    AiRequestSettings,
    /// AI tools as clients (docs/ai-apps-reference.md): call one action from Code
    /// Hangar's closed action table, with typed arguments (`{action, args}`).
    AppAction,
    /// The actions an AI tool can call now, with their arguments.
    ListAppActions,
    /// Propose changing the AI backup or recovery folder:
    /// `{ "setting": "backup_folder" | "recovery_folder", "folder": "C:\\..." }`.
    /// Always a Windows question showing the old and new folder.
    RequestSettingChange,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRequest {
    pub protocol: String,
    pub request_id: String,
    pub token: Option<String>,
    pub method: AgentMethod,
    #[serde(default)]
    pub params: Value,
}

impl std::fmt::Debug for AgentRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_token = self.token.as_ref().map(|_| "[REDACTED]");
        f.debug_struct("AgentRequest")
            .field("protocol", &self.protocol)
            .field("request_id", &self.request_id)
            .field("token", &redacted_token)
            .field("method", &self.method)
            .field("params", &self.params)
            .finish()
    }
}

fn wipe_string(secret: &mut String) {
    // SAFETY: We overwrite every initialized byte of the live String buffer with
    // `0_u8` (valid UTF-8) via volatile writes so the compiler cannot elide the
    // clear before deallocation, then empty the String.
    let bytes = unsafe { secret.as_bytes_mut() };
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    secret.clear();
}

impl Drop for AgentRequest {
    fn drop(&mut self) {
        if let Some(token) = self.token.as_mut() {
            wipe_string(token);
        }
    }
}

impl AgentRequest {
    /// Validate the bounded wire envelope before authentication or dispatch.
    /// Method-specific parameter schemas remain the dispatcher's responsibility.
    pub fn validate_wire(&self) -> Result<(), String> {
        if self.protocol.len() > 64 || self.protocol.chars().any(char::is_control) {
            return Err("The protocol field has invalid bounds or characters.".to_string());
        }
        validate_request_id(&self.request_id)?;
        if let Some(token) = self.token.as_deref() {
            if token.len() > MAX_TOKEN_BYTES || token.chars().any(char::is_control) {
                return Err("The access token has invalid bounds or characters.".to_string());
            }
        }
        if !self.params.is_null() && !self.params.is_object() {
            return Err("Request params must be a JSON object or null.".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentResponse {
    pub protocol: String,
    pub request_id: String,
    pub ok: bool,
    pub result: Option<Value>,
    pub error: Option<String>,
}

impl AgentResponse {
    pub fn success(request_id: impl Into<String>, result: Value) -> Self {
        Self {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(request_id: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            ok: false,
            result: None,
            error: Some(error.into()),
        }
    }

    pub fn validate_wire(&self) -> Result<(), String> {
        if self.protocol != PROTOCOL_VERSION {
            return Err(format!(
                "Unsupported response protocol. Expected {PROTOCOL_VERSION}."
            ));
        }
        validate_request_id(&self.request_id)?;
        if self.error.as_ref().is_some_and(|error| {
            error.len() > MAX_ERROR_BYTES || error.chars().any(|character| character == '\0')
        }) {
            return Err("The response error has invalid bounds or characters.".to_string());
        }
        // "Nothing" is an answer too, and it arrives as a null result, which reads the same as
        // no result at all.
        match (self.ok, self.result.is_some(), self.error.is_some()) {
            (true, _, false) | (false, false, true) => Ok(()),
            _ => Err("The response success/error fields are inconsistent.".to_string()),
        }
    }
}

fn validate_request_id(request_id: &str) -> Result<(), String> {
    if request_id.is_empty()
        || request_id.len() > MAX_REQUEST_ID_BYTES
        || request_id.chars().any(char::is_control)
    {
        return Err("The request ID has invalid bounds or characters.".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAgentTransportError {
    InvalidInput(String),
    Unavailable(String),
    Timeout(String),
    Identity(String),
    Protocol(String),
    Io(String),
}

impl LocalAgentTransportError {
    /// Stable machine-readable category for CLI exit-code/JSON mapping.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "invalid_input",
            Self::Unavailable(_) => "broker_unavailable",
            Self::Timeout(_) => "transport_timeout",
            Self::Identity(_) => "peer_identity_rejected",
            Self::Protocol(_) => "protocol_error",
            Self::Io(_) => "transport_io_error",
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Timeout(_) | Self::Io(_))
    }
}

impl fmt::Display for LocalAgentTransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidInput(message)
            | Self::Unavailable(message)
            | Self::Timeout(message)
            | Self::Identity(message)
            | Self::Protocol(message)
            | Self::Io(message) => message,
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for LocalAgentTransportError {}

/// Exact local process claim carried by a private session descriptor. The pipe
/// client re-reads all fields from the live process before sending credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalProcessIdentity {
    pub pid: u32,
    pub started_100ns: u64,
    pub session_id: u32,
    pub user_sid: String,
    pub image_path: String,
}

pub type RequestHandler = Arc<dyn Fn(AgentRequest) -> AgentResponse + Send + Sync + 'static>;

pub fn random_token(bytes: usize) -> Result<String, String> {
    if bytes == 0 || bytes > 1024 {
        return Err("The requested secure token length is outside its fixed bounds.".to_string());
    }
    let mut buffer = SensitiveBytes::new(bytes);
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buffer.as_mut_slice().as_mut_ptr(),
                buffer.as_slice().len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err(format!(
                "Windows secure random generation failed with status {status}."
            ));
        }
    }
    #[cfg(not(windows))]
    {
        return Err("Access keys for other AI tools work only on Windows.".to_string());
    }

    let mut encoded = String::with_capacity(buffer.as_slice().len() * 2);
    for byte in buffer.as_slice() {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    Ok(encoded)
}

/// Heap bytes that are cleared with volatile writes before deallocation. This
/// keeps access tokens and random source bytes out of reusable allocator pages.
struct SensitiveBytes(Vec<u8>);

impl SensitiveBytes {
    fn new(bytes: usize) -> Self {
        Self(vec![0_u8; bytes])
    }

    fn from_vec(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    fn as_slice(&self) -> &[u8] {
        &self.0
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.0
    }

    fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }
}

impl Drop for SensitiveBytes {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            // SAFETY: `byte` is a valid unique pointer into this live Vec. A
            // volatile write prevents the compiler from eliding the clear.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(all(windows, feature = "agent_automation"))]
mod windows_transport;

#[cfg(all(windows, feature = "agent_automation"))]
pub use windows_transport::{current_process_identity, LocalAgentClient, LocalAgentServer};
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_hex_and_not_reused() {
        let first = random_token(32).unwrap();
        let second = random_token(32).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|character| character.is_ascii_hexdigit()));
        assert_ne!(first, second);
        assert!(random_token(0).is_err());
        assert!(random_token(1025).is_err());
    }

    #[test]
    fn protocol_round_trip_preserves_method_and_request_id() {
        let request = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "request-1".to_string(),
            token: None,
            method: AgentMethod::Status,
            params: Value::Null,
        };
        let encoded = serde_json::to_vec(&request).unwrap();
        let decoded: AgentRequest = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.request_id, "request-1");
        assert_eq!(decoded.method, AgentMethod::Status);
    }

    #[test]
    fn protocol_names_expose_inspection_and_authenticated_discovery_only() {
        assert_eq!(
            serde_json::to_value(AgentMethod::WhoAmI).unwrap(),
            "who_am_i"
        );
        assert_eq!(
            serde_json::to_value(AgentMethod::Capabilities).unwrap(),
            "capabilities"
        );
        assert_eq!(
            serde_json::to_value(AgentMethod::CleanupInspect).unwrap(),
            "cleanup_inspect"
        );
        assert_eq!(
            serde_json::to_value(AgentMethod::CleanupRequestReview).unwrap(),
            "cleanup_request_review"
        );
        assert_eq!(
            serde_json::to_value(AgentMethod::CliRevocationVerify).unwrap(),
            "cli_revocation_verify"
        );
        assert!(serde_json::from_str::<AgentMethod>("\"agent_plan_execute\"").is_err());
        // Retired: an app can no longer send Code Hangar a key.
        assert!(serde_json::from_str::<AgentMethod>("\"request_key_save\"").is_err());
    }

    #[test]
    fn retired_cleanup_request_names_still_decode_for_explicit_server_refusal() {
        for (wire, expected) in [
            (
                "request_backup_protected",
                AgentMethod::RequestBackupProtected,
            ),
            ("request_move_to_holding", AgentMethod::RequestMoveToHolding),
            (
                "request_permanent_delete",
                AgentMethod::RequestPermanentDelete,
            ),
        ] {
            let decoded = serde_json::from_value::<AgentMethod>(serde_json::json!(wire)).unwrap();
            assert_eq!(decoded, expected);
        }
    }

    #[test]
    fn wire_envelopes_reject_unknown_or_unbounded_fields() {
        let unknown = serde_json::json!({
            "protocol": PROTOCOL_VERSION,
            "requestId": "strict-1",
            "token": null,
            "method": "status",
            "params": null,
            "unexpected": true
        });
        assert!(serde_json::from_value::<AgentRequest>(unknown).is_err());

        let invalid_id = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "x".repeat(MAX_REQUEST_ID_BYTES + 1),
            token: None,
            method: AgentMethod::Status,
            params: Value::Null,
        };
        assert!(invalid_id.validate_wire().is_err());

        let invalid_token = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "strict-2".to_string(),
            token: Some("x".repeat(MAX_TOKEN_BYTES + 1)),
            method: AgentMethod::Status,
            params: Value::Null,
        };
        assert!(invalid_token.validate_wire().is_err());

        let scalar_params = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "strict-3".to_string(),
            token: None,
            method: AgentMethod::Status,
            params: serde_json::json!(true),
        };
        assert!(scalar_params.validate_wire().is_err());
    }

    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn repeated_immediate_responses_are_consumed_before_disconnect() {
        let endpoint_id = random_token(16).unwrap();
        let handler: RequestHandler = Arc::new(|request| {
            AgentResponse::success(
                request.request_id.clone(),
                serde_json::json!({
                    "local": true,
                    "proof": "x".repeat(32 * 1024)
                }),
            )
        });
        let server = LocalAgentServer::start(&endpoint_id, handler).unwrap();
        let client =
            LocalAgentClient::new(server.endpoint(), server.process_identity().clone()).unwrap();

        for sequence in 0..64 {
            let request_id = format!("pipe-test-{sequence}");
            let response = client
                .call(&AgentRequest {
                    protocol: PROTOCOL_VERSION.to_string(),
                    request_id: request_id.clone(),
                    token: None,
                    method: AgentMethod::Status,
                    params: Value::Null,
                })
                .unwrap();
            assert!(response.ok);
            assert_eq!(response.request_id, request_id);
            let result = response.result.unwrap();
            assert_eq!(result["local"], true);
            assert_eq!(result["proof"].as_str().unwrap().len(), 32 * 1024);
        }
    }

    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn client_rejects_a_descriptor_pid_mismatch_before_dispatch() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let called = Arc::new(AtomicBool::new(false));
        let handler_called = Arc::clone(&called);
        let handler: RequestHandler = Arc::new(move |request| {
            handler_called.store(true, Ordering::SeqCst);
            AgentResponse::success(request.request_id.clone(), serde_json::json!({}))
        });
        let endpoint_id = random_token(16).unwrap();
        let server = LocalAgentServer::start(&endpoint_id, handler).unwrap();
        let mut wrong_identity = server.process_identity().clone();
        wrong_identity.pid = if wrong_identity.pid == u32::MAX {
            wrong_identity.pid - 1
        } else {
            wrong_identity.pid + 1
        };
        let client = LocalAgentClient::new(server.endpoint(), wrong_identity).unwrap();
        let error = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "wrong-server".to_string(),
                token: Some("credential-must-not-be-sent".to_string()),
                method: AgentMethod::WhoAmI,
                params: Value::Null,
            })
            .unwrap_err();
        assert_eq!(error.code(), "peer_identity_rejected");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!called.load(Ordering::SeqCst));
    }

    #[test]
    fn a_response_is_either_an_answer_or_an_error() {
        let read = |ok: bool, result: Value, error: Value| {
            serde_json::from_value::<AgentResponse>(serde_json::json!({
                "protocol": PROTOCOL_VERSION,
                "requestId": "answer-1",
                "ok": ok,
                "result": result,
                "error": error,
            }))
            .unwrap()
            .validate_wire()
        };
        assert!(read(true, serde_json::json!([]), Value::Null).is_ok());
        assert!(read(true, Value::Null, Value::Null).is_ok());
        assert!(read(false, Value::Null, serde_json::json!("No.")).is_ok());
        assert!(read(true, Value::Null, serde_json::json!("No.")).is_err());
        assert!(read(false, serde_json::json!([]), serde_json::json!("No.")).is_err());
        assert!(read(false, Value::Null, Value::Null).is_err());
    }

    /// Reaching the program and waiting for what it answers are two waits: some answers take
    /// longer to work out than any program that is there takes to pick up the call.
    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn client_waits_longer_for_an_answer_than_for_the_connection() {
        let handler: RequestHandler = Arc::new(|request| {
            std::thread::sleep(std::time::Duration::from_millis(600));
            AgentResponse::success(request.request_id.clone(), Value::Null)
        });
        let endpoint_id = random_token(16).unwrap();
        let server = LocalAgentServer::start(&endpoint_id, handler).unwrap();
        let client = LocalAgentClient::new(server.endpoint(), server.process_identity().clone())
            .unwrap()
            .with_timeout(std::time::Duration::from_millis(200))
            .unwrap()
            .with_answer_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let response = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "slow-nothing".to_string(),
                token: None,
                method: AgentMethod::Status,
                params: Value::Null,
            })
            .unwrap();
        assert!(response.ok);
        assert_eq!(response.result.unwrap_or(Value::Null), Value::Null);
    }

    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn client_cancels_a_response_read_at_its_deadline() {
        let handler: RequestHandler = Arc::new(|request| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            AgentResponse::success(request.request_id.clone(), serde_json::json!({}))
        });
        let endpoint_id = random_token(16).unwrap();
        let server = LocalAgentServer::start(&endpoint_id, handler).unwrap();
        let client = LocalAgentClient::new(server.endpoint(), server.process_identity().clone())
            .unwrap()
            .with_timeout(std::time::Duration::from_millis(100))
            .unwrap();
        let error = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "deadline".to_string(),
                token: None,
                method: AgentMethod::Status,
                params: Value::Null,
            })
            .unwrap_err();
        assert_eq!(error.code(), "transport_timeout");
    }

    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn first_pipe_instance_cannot_be_replaced() {
        let endpoint_id = random_token(16).unwrap();
        let handler: RequestHandler = Arc::new(|request| {
            AgentResponse::success(request.request_id.clone(), serde_json::json!({}))
        });
        let _server = LocalAgentServer::start(&endpoint_id, Arc::clone(&handler)).unwrap();
        assert!(LocalAgentServer::start(&endpoint_id, handler).is_err());
    }

    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn stalled_clients_release_the_bounded_server_slots() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, SECURITY_IDENTIFICATION,
            SECURITY_SQOS_PRESENT,
        };
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

        let endpoint_id = random_token(16).unwrap();
        let handler: RequestHandler = Arc::new(|request| {
            AgentResponse::success(
                request.request_id.clone(),
                serde_json::json!({ "local": true }),
            )
        });
        let server = windows_transport::LocalAgentServer::start_for_test(
            &endpoint_id,
            handler,
            std::time::Duration::from_millis(100),
        )
        .unwrap();
        let endpoint = std::ffi::OsStr::new(server.endpoint())
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();

        let mut stalled = Vec::new();
        for _ in 0..MAX_LIVE_PIPE_CLIENTS {
            assert_ne!(unsafe { WaitNamedPipeW(endpoint.as_ptr(), 2_000) }, 0);
            let handle = unsafe {
                CreateFileW(
                    endpoint.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            assert_ne!(handle, windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE);
            stalled.push(handle);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));

        let client = LocalAgentClient::new(server.endpoint(), server.process_identity().clone())
            .unwrap()
            .with_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let response = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "after-stall".to_string(),
                token: None,
                method: AgentMethod::Status,
                params: Value::Null,
            })
            .unwrap();
        assert!(response.ok);

        for handle in stalled {
            unsafe { CloseHandle(handle) };
        }
    }

    #[test]
    fn agent_request_debug_redacts_token() {
        let secret_token = "super-secret-agent-request-token-9876543210";
        let with_token = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "req-redacted".to_string(),
            token: Some(secret_token.to_string()),
            method: AgentMethod::WhoAmI,
            params: Value::Null,
        };
        let rendered = format!("{with_token:?}");
        assert!(
            !rendered.contains(secret_token),
            "AgentRequest Debug output must never leak token: {rendered}"
        );
        assert!(rendered.contains("Some(\"[REDACTED]\")"), "{rendered}");
        assert!(rendered.contains("req-redacted"), "{rendered}");

        let without_token = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "req-none".to_string(),
            token: None,
            method: AgentMethod::Status,
            params: Value::Null,
        };
        let rendered_none = format!("{without_token:?}");
        assert!(rendered_none.contains("token: None"), "{rendered_none}");
    }
}
