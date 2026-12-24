//! Connected-AI-app server runtime: a hand-rolled JSON-RPC 2.0 stdio transport
//! speaking the Model Context Protocol (MCP), so the AI apps Code Hangar catalogs
//! (Claude, Cursor, Codex, …) can read — and, when the user enables AI write mode,
//! annotate — the curated knowledge: comments on projects, folders and files, plus
//! a no-bodies project-context summary.
//!
//! Safety shape (mirrored in SECURITY_INVARIANTS.md):
//! - **stdio only.** One short-lived child process, one peer, no socket/port/
//!   listener. stdout carries ONLY framed JSON-RPC; every diagnostic goes to stderr.
//! - **One policy path.** Every tool call is translated into a
//!   [`hangar_agent::AgentRequest`] and dispatched through
//!   [`hangar_api::dispatch_agent_request`], which runs the SAME token auth, scope
//!   and project gates, and audit log as the in-process named-pipe server. This
//!   crate retains `AppState` only to call those public API boundaries; it never
//!   opens or queries the catalog directly and re-implements no authorization.
//! - **File contents only with permission.** No tool of this crate reads a file
//!   itself: contents go out only through an app action that needs the `read_body`
//!   permission, and private files stay hidden unless the person says yes.

#[cfg(test)]
extern crate hangar_test_fixtures as _;

// Only debug builds stop a test before a real Windows question or sign-in window
// (`hangar_core::native_questions_forbidden`), so tests that link hangar-api never build
// with --release.
#[cfg(all(test, not(debug_assertions)))]
compile_error!("Tests that link hangar-api must not be built with --release: a release test build can open real Windows questions. Run them without --release.");

use std::io::{self, BufRead, Read, Write};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hangar_agent::{AgentMethod, AgentRequest, AgentResponse};
use hangar_api::key_requests::{wipe_json, WipedOnDrop, Zeroize};
use hangar_api::AppState;
use serde_json::{json, Value};

/// The MCP protocol revisions this server implements. On `initialize` we echo the
/// client's offered version when it is one of these (so a newer client is not forced
/// to downgrade), otherwise we answer with our latest supported (`SUPPORTED_PROTOCOL_VERSIONS[0]`).
/// Newest first. The local host smoke exercises `2025-03-26`; unit negotiation/parser
/// coverage exercises all three revisions. The stdio transport accepts one JSON-RPC
/// message per line and rejects a top-level array explicitly; none of these negotiated
/// revisions makes batch-array support a capability of this server.
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// The version answered when the client offers none, or one we do not implement.
const LATEST_PROTOCOL_VERSION: &str = SUPPORTED_PROTOCOL_VERSIONS[0];
/// Identity reported in `initialize` → `serverInfo`.
const SERVER_NAME: &str = "code-hangar";
/// The crate version, which IS the product version: this crate and the desktop app
/// both inherit the single `version.workspace` value, so `CARGO_PKG_VERSION` already
/// tracks the shipped Code Hangar version — no separate sync is needed.
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Largest single JSON-RPC line accepted from the peer (bytes). Matches the agent
/// protocol response bound so a misbehaving peer cannot push us to allocate without
/// limit.
const MAX_LINE_BYTES: usize = hangar_agent::MAX_RESPONSE_BYTES;

// JSON-RPC 2.0 error codes used here.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
/// MCP resource-not-found (spec code, distinct from JSON-RPC method-not-found). Used
/// when a `resources/read` names a resource we do not expose.
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Owns one parsed JSON request tree and overwrites all of its string values before
/// releasing their allocations. Keeping the wipe in `Drop` makes early protocol
/// exits (for example, rejected batches and notifications without an `id`) follow
/// the same cleanup path as ordinary requests.
struct WipedJson(Value);

impl WipedJson {
    fn new(value: Value) -> Self {
        Self(value)
    }
}

impl Deref for WipedJson {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for WipedJson {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for WipedJson {
    fn drop(&mut self) {
        wipe_json(&mut self.0);
        #[cfg(test)]
        record_json_wipe(&self.0);
    }
}

#[cfg(test)]
thread_local! {
    /// Test-only observation of the production `Drop` path. Thread-local state keeps
    /// focused wipe assertions deterministic under the parallel Rust test runner.
    static JSON_WIPE_AUDIT: std::cell::Cell<(usize, bool)> = const {
        std::cell::Cell::new((0, true))
    };
}

#[cfg(test)]
fn record_json_wipe(value: &Value) {
    fn strings_are_empty(value: &Value) -> bool {
        match value {
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.iter().all(strings_are_empty),
            // Terminal wiping consumes object entries so their owned key strings can
            // be zeroized without violating the map's lookup invariants.
            Value::Object(map) => map.is_empty(),
            _ => true,
        }
    }

    JSON_WIPE_AUDIT.with(|audit| {
        let (count, all_strings_wiped) = audit.get();
        audit.set((count + 1, all_strings_wiped && strings_are_empty(value)));
    });
}

/// How a tool is gated, so `tools/list` can advertise only what the held app could
/// actually invoke. This mirrors the enforcement in `hangar-api` — it never replaces
/// it (every `tools/call` still runs the full authenticated, scope- and toggle-gated
/// dispatch); it just hides tools an app cannot use from the advertised catalog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolGate {
    /// A read-only tool available whenever the app holds this read scope (every read
    /// tool currently requires one — `read_structure`, `read_graph` or
    /// `history_search`), so an unresolved token, holding no scope, is shown none.
    Read(&'static str),
    /// An own-comment write: needs the given scope (`comments_write`), the global
    /// comment-write toggle and an inactive Pause switch.
    CommentWrite(&'static str),
    /// A queue-only `request_*` tool: needs the given scope, an inactive Pause
    /// switch and the total-control tier. It only FILES a request; nothing executes
    /// until a human approves.
    Request(&'static str),
}

/// How a tool behaves, surfaced to the client as MCP `annotations` so an app (and its
/// user) can reason about a tool before calling it. Read tools are read-only; the
/// queue-only `request_*` tools change nothing themselves (they only file a request a
/// human must approve); comment writes mutate but are non-destructive and reversible.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolBehavior {
    ReadOnly,
    CommentWrite,
    QueueOnlyRequest,
    /// Files a request whose approved outcome deletes files.
    DestructiveRequest,
    /// One of Code Hangar's own actions (AI tools as clients). Reads and reversible
    /// changes; irreversible ones wait for the person.
    AppAction,
}

/// One MCP tool, paired with the agent method it is translated into. The tool's
/// JSON `arguments` are passed straight through as the agent request `params`
/// because the agent param structs already use the same camelCase keys.
struct ToolDef {
    name: &'static str,
    /// A short human-readable title (MCP `title`), distinct from the machine `name`.
    title: &'static str,
    description: &'static str,
    method: AgentMethod,
    input_schema: fn() -> Value,
    gate: ToolGate,
    behavior: ToolBehavior,
}

impl ToolBehavior {
    /// The MCP `annotations` object for this behavior. Read tools set
    /// `readOnlyHint:true`; the queue-only request tools set every hint to false
    /// (they neither read, mutate, nor destroy directly — they only file a request);
    /// comment writes are non-read, non-destructive mutations.
    fn annotations(self) -> Value {
        match self {
            ToolBehavior::ReadOnly => json!({ "readOnlyHint": true }),
            ToolBehavior::QueueOnlyRequest => json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false
            }),
            ToolBehavior::CommentWrite => json!({
                "readOnlyHint": false,
                "destructiveHint": false
            }),
            ToolBehavior::AppAction => json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false
            }),
            ToolBehavior::DestructiveRequest => json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false
            }),
        }
    }
}

impl ToolGate {
    /// Whether the held app — with the given catalog context — may be advertised this
    /// tool. Reads stay visible through Pause. Own-comment writes also require the
    /// comment-write toggle; `request_*` tools require the total-control tier; every
    /// write/request is hidden while Pause is active. When the token did not resolve
    /// (`has_scope` is false for everything), no tool passes — every tool requires some
    /// scope — so an unknown/revoked token is advertised nothing at all, the safest
    /// possible minimum. (A real read still needs a real read scope, so an app that
    /// authenticates but holds no scopes likewise sees an empty catalog.)
    fn visible_to(self, ctx: &hangar_api::McpCatalogContext) -> bool {
        match self {
            ToolGate::Read(scope) => ctx.has_scope(scope),
            ToolGate::CommentWrite(scope) => {
                !ctx.pause_all_ai_changes && ctx.comment_write_enabled && ctx.has_scope(scope)
            }
            ToolGate::Request(scope) => {
                !ctx.pause_all_ai_changes && ctx.total_control_enabled && ctx.has_scope(scope)
            }
        }
    }
}

fn add_folder_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The folder on this PC, for example C:\\old\\project." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

fn delete_files_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "nodeId": { "type": "integer", "description": "The Code Hangar node id of the project or folder." },
            "way": {
                "type": "string",
                "enum": ["backup_then_delete", "recycle_bin", "delete_permanently"],
                "description": "backup_then_delete copies the files to the person's backup folder for AI requests first; recycle_bin sends them to the Windows Recycle Bin; delete_permanently can't be undone."
            }
        },
        "required": ["nodeId", "way"],
        "additionalProperties": false
    })
}

fn setting_change_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "setting": { "type": "string", "enum": ["backup_folder", "recovery_folder"] },
            "folder": { "type": "string", "description": "An existing folder on this PC." }
        },
        "required": ["setting", "folder"],
        "additionalProperties": false
    })
}

fn app_action_schema() -> Value {
    let actions: Vec<&str> = hangar_api::ai_client_surface::AI_CLIENT_ACTIONS
        .iter()
        .map(|action| action.name)
        .collect();
    json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": actions,
                "description": "One action from list_app_actions."
            },
            "args": {
                "type": "object",
                "description": "The action's arguments, as list_app_actions describes them (camelCase)."
            }
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

fn no_arguments_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn node_id_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "nodeId": { "type": "integer", "description": "The Code Hangar node id of the project, folder or file." }
        },
        "required": ["nodeId"],
        "additionalProperties": false
    })
}

fn add_comment_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The exact granted project membership to annotate." },
            "nodeId": { "type": "integer", "description": "The node id within that exact project membership." },
            "body": { "type": "string", "description": "The comment text. Stored locally and encrypted; never sent anywhere." }
        },
        "required": ["projectId", "nodeId", "body"],
        "additionalProperties": false
    })
}

fn edit_comment_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "commentId": { "type": "integer", "description": "The id of a comment THIS app authored. Human comments cannot be edited." },
            "body": { "type": "string", "description": "The replacement comment text." }
        },
        "required": ["commentId", "body"],
        "additionalProperties": false
    })
}

fn project_id_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The Code Hangar project (node) id." }
        },
        "required": ["projectId"],
        "additionalProperties": false
    })
}

fn project_node_id_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The exact Code Hangar project membership to query." },
            "nodeId": { "type": "integer", "description": "The node id within that project membership." }
        },
        "required": ["projectId", "nodeId"],
        "additionalProperties": false
    })
}

fn request_comment_change_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "commentId": { "type": "integer", "description": "The id of the comment to change (may be a human comment)." },
            "action": { "type": "string", "enum": ["edit", "delete"], "description": "Whether to request an edit or a delete." },
            "body": { "type": "string", "description": "The proposed new text (required for an edit)." }
        },
        "required": ["commentId", "action"],
        "additionalProperties": false
    })
}

fn no_args_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn nav_id_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "navId": { "type": "integer", "description": "The nav-tree id of the folder (from list_project_nav)." }
        },
        "required": ["navId"],
        "additionalProperties": false
    })
}

fn project_graph_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The Code Hangar project (node) id." },
            "limit": {
                "type": "integer",
                "minimum": 25,
                "maximum": 1000,
                "description": "Maximum number of graph nodes to return (default 300; allowed range 25 to 1000)."
            }
        },
        "required": ["projectId"],
        "additionalProperties": false
    })
}

fn nav_children_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The Code Hangar project (node) id." },
            "parentNavId": { "type": "integer", "description": "The folder to list children of (omit for the project root)." },
            "limit": { "type": "integer", "description": "Page size (default 200)." },
            "offset": { "type": "integer", "description": "Page offset (default 0)." }
        },
        "required": ["projectId"],
        "additionalProperties": false
    })
}

fn orphan_assets_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The project to scan for orphan assets." },
            "minSizeBytes": { "type": "integer", "description": "Ignore candidates smaller than this." },
            "assetKind": { "type": "string", "description": "Optional asset-kind filter." },
            "minConfidence": { "type": "string", "description": "Optional minimum confidence (e.g. \"high\")." },
            "includePartial": { "type": "boolean", "description": "Include candidates with partial footprints." },
            "limit": { "type": "integer", "description": "Maximum candidates to return (default 50)." }
        },
        "required": ["projectId"],
        "additionalProperties": false
    })
}

fn duplicate_candidates_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "projectId": { "type": "integer", "description": "The project to scan for duplicate files." },
            "minSizeBytes": { "type": "integer", "description": "Ignore groups whose files are smaller than this." },
            "fileKind": { "type": "string", "description": "Optional file-kind filter." },
            "limit": { "type": "integer", "description": "Maximum duplicate groups to return (default 25)." }
        },
        "required": ["projectId"],
        "additionalProperties": false
    })
}

fn search_sessions_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "description": "Text to search for (at least 3 characters)." },
            "projectId": { "type": "integer", "description": "Restrict the search to this project's sessions." },
            "limit": { "type": "integer", "description": "Maximum hits to return (1-50, default 20)." }
        },
        "required": ["query", "projectId"],
        "additionalProperties": false
    })
}

/// The full, fixed tool catalogue: a set of pre-cooked, read-only (plus the gated
/// comment writes) functions an app can use to DISCOVER a project's main
/// functionalities — its catalog, context, navigation, dependency graph and cleanup
/// intelligence — never its file or session bodies. Reads need the
/// `read_structure`/`read_graph`/`comments_read`/`history_search` scope as noted;
/// the comment writes need `comments_write` AND the global AI-write toggle. No tool
/// deletes a comment or exposes a file body, and no tool executes an irreversible or
/// human-data action directly — `request_comment_change` only queues a request.
fn tools() -> Vec<ToolDef> {
    vec![
        // ---- Comments (read + gated write) ----
        ToolDef {
            name: "list_comments",
            title: "List comments",
            description: "List comments for one exact project and node membership. Shared-node comments belonging to other projects are not returned. Read-only.",
            method: AgentMethod::CommentsList,
            input_schema: project_node_id_schema,
            gate: ToolGate::Read("comments_read"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "add_comment",
            title: "Add a comment",
            description: "Add a comment to one exact project and node membership. Works only when the person has turned on \"Let AI apps write comments\" in Code Hangar. The comment is marked as written by this app and can never overwrite a comment someone else wrote. Code Hangar must be running (near the clock is enough): it writes the comment itself and records it in this app's history (the answer says it was handed over; list_my_requests shows the outcome).",
            method: AgentMethod::CommentsAdd,
            input_schema: add_comment_schema,
            gate: ToolGate::CommentWrite("comments_write"),
            behavior: ToolBehavior::CommentWrite,
        },
        ToolDef {
            name: "edit_comment",
            title: "Edit your comment",
            description: "Edit a comment that this app wrote earlier. The person's comments and other apps' comments are refused. Code Hangar must be running (near the clock is enough): it makes the change itself and records it in this app's history (list_my_requests shows the outcome).",
            method: AgentMethod::CommentsEdit,
            input_schema: edit_comment_schema,
            gate: ToolGate::CommentWrite("comments_write"),
            behavior: ToolBehavior::CommentWrite,
        },
        ToolDef {
            name: "request_comment_change",
            title: "Request a comment change",
            description: "Ask to edit or delete a comment, including one the person wrote. Works only when the person has turned on \"Let AI apps make changes\" in Code Hangar (off by default). This changes nothing by itself: it sends a request the person must approve in Code Hangar, which can back up the comment first.",
            method: AgentMethod::RequestCommentChange,
            input_schema: request_comment_change_schema,
            gate: ToolGate::Request("comments_write"),
            behavior: ToolBehavior::QueueOnlyRequest,
        },
        // ---- Discovery: structure & context (read_structure) ----
        ToolDef {
            name: "list_catalog",
            title: "List projects",
            description: "List the projects this app may see: id, name, folder, the AI app it belongs to and scan state. Only the projects the person gave this app, never their full list. Start here. Takes no arguments.",
            method: AgentMethod::ListCatalog,
            input_schema: no_args_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "get_project_context",
            title: "Get project docs",
            description: "Get a project's details and its project docs (README, AGENTS.md and similar), the main ones first and at most 80: names and paths only, never file contents. contextCount says how many there are in all. For what the README says and how to run the project, use call_app_action project_context_summary.",
            method: AgentMethod::AgentProjectContext,
            input_schema: project_id_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_context_files",
            title: "List project docs",
            description: "List just a project's docs (names and paths, never file contents), the main ones first and at most 80. contextCount says how many there are in all.",
            method: AgentMethod::ListContextFiles,
            input_schema: project_id_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_project_nav",
            title: "List project files",
            description: "Page through a project's folders and files (names, sizes and flags, never file contents). Pass a parentNavId to go into a folder. To get the ids of a path such as docs/guide.md, use call_app_action project_nav_path.",
            method: AgentMethod::ListProjectNav,
            input_schema: nav_children_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "explain_folder",
            title: "Explain a folder",
            description: "Explain what a folder is for and why Code Hangar thinks so, by nav id from list_project_nav. No file contents.",
            method: AgentMethod::ExplainFolder,
            input_schema: nav_id_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "project_git_status",
            title: "Project Git status",
            description: "A project's Git details: whether it uses Git, the current branch, the latest commit and the origin URL. No file contents.",
            method: AgentMethod::ProjectGitStatus,
            input_schema: project_id_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_adapters",
            title: "List supported AI apps",
            description: "List the AI apps whose project lists and conversations Code Hangar can read (fixed information, not the person's data). Takes no arguments.",
            method: AgentMethod::ListAdapters,
            input_schema: no_args_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_my_requests",
            title: "List your requests",
            description: "List the requests this app has sent and their status (id, method, status, when it was sent and answered). Only this app's requests, never another app's. Read-only: use it to see whether a request was approved or rejected. Takes no arguments.",
            method: AgentMethod::ListMyRequests,
            input_schema: no_args_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        // ---- Discovery: dependency graph & cleanup intelligence (read_graph) ----
        ToolDef {
            name: "get_project_graph",
            title: "Get file links",
            description: "A project's file links: which files point to which, plus the issues found (structure only, no file contents).",
            method: AgentMethod::GetProjectGraph,
            input_schema: project_graph_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "node_relationships",
            title: "Links for one item",
            description: "The links into and out of one file or folder, inside one project. Both projectId and nodeId are required; links into projects you can't see are left out.",
            method: AgentMethod::NodeRelationships,
            input_schema: project_node_id_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_orphan_assets",
            title: "List files with no known links",
            description: "List media, model and data files in a project that nothing appears to link to, the largest first. total counts all of them, also those left out by limit. That's a hint, not proof they're unused. Read-only; nothing is ever deleted here.",
            method: AgentMethod::ListOrphanAssets,
            input_schema: orphan_assets_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "node_orphan_status",
            title: "Check one file for links",
            description: "Whether one file looks like it has no known links inside one project, and why (how many links, how sure). Both projectId and nodeId are required.",
            method: AgentMethod::NodeOrphanStatus,
            input_schema: project_node_id_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "list_duplicate_candidates",
            title: "List possible duplicates",
            description: "List groups of files in a project that look identical (same size and same beginning, not yet compared byte by byte). Files in projects you can't see are left out.",
            method: AgentMethod::ListDuplicateCandidates,
            input_schema: duplicate_candidates_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "confirm_duplicate_group",
            title: "Compare every byte of duplicates",
            description: "Compare every byte of a file's possible-duplicate group and report how much space the extra copies use. Files in projects you can't see are left out.",
            method: AgentMethod::ConfirmDuplicateGroup,
            input_schema: node_id_schema,
            gate: ToolGate::Read("read_graph"),
            behavior: ToolBehavior::ReadOnly,
        },
        // ---- Discovery: sessions (history_search) ----
        ToolDef {
            name: "search_sessions",
            title: "Search AI conversations",
            description: "Search a project's AI conversations for a phrase and get short snippets with secrets hidden (never the full conversation). Needs a projectId.",
            method: AgentMethod::DeepHistorySearch,
            input_schema: search_sessions_schema,
            gate: ToolGate::Read("history_search"),
            behavior: ToolBehavior::ReadOnly,
        },
        // ---- Queue-only non-cleanup requests. Cleanup over an AI-facing
        // harness is available only through the CLI's typed inspect ->
        // request-review capability flow. Legacy backup/move/permanent-delete
        // AgentMethod variants remain internal compatibility surface and are
        // deliberately unrepresentable as MCP tool names; the request
        // tools below are the only way an app asks for a backup, move or delete.
        // An app never sends an AI key: it asks the person to type one (the
        // `request_key_entry` app action), and Windows' own key window takes it.
        // ---- Requests from AI apps (docs/ai-apps-reference.md). Each tool only files a
        // request and the running Code Hangar does it as the person. Adding a folder and a
        // backup need no confirmation; moves, deletes and folder changes wait for the
        // person (a Windows question or Code Hangar's request list).
        // ---- AI tools as clients (docs/ai-apps-reference.md): Code Hangar's own actions,
        // from one closed table. Each action checks its scope and the app's projects.
        ToolDef {
            name: "list_app_actions",
            title: "List what you can do in Code Hangar",
            description: "The Code Hangar actions you can call with call_app_action, what each does, its arguments and whether you have the permission it needs. You work with the projects the person gave you, like the person does in the app. Moving and deleting always wait for the person; your own permissions can't be changed.",
            method: AgentMethod::ListAppActions,
            input_schema: no_arguments_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "call_app_action",
            title: "Do something in Code Hangar",
            description: "Call one Code Hangar action by name with its arguments, as the person would in the app. See list_app_actions for the actions and their arguments. Private files stay hidden unless the person allows them.",
            method: AgentMethod::AppAction,
            input_schema: app_action_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::AppAction,
        },
        ToolDef {
            name: "get_ai_request_settings",
            title: "Read the AI request settings",
            description: "Where backups and moves you ask for go (the person's backup and recovery folders for AI requests) and how the person confirms moves and deletes. Read-only: only the person changes these, and you can propose a folder with request_setting_change.",
            method: AgentMethod::AiRequestSettings,
            input_schema: no_arguments_schema,
            gate: ToolGate::Read("read_structure"),
            behavior: ToolBehavior::ReadOnly,
        },
        ToolDef {
            name: "request_add_folder",
            title: "Ask to add a folder to the projects",
            description: "Ask Code Hangar to add a folder on this PC to the person's projects and scan it, so it can be checked and cleaned up. Only folders in the projects can be backed up, moved or deleted. No confirmation is needed: scanning only reads files. Then you can see the new project.",
            method: AgentMethod::RequestAddFolder,
            input_schema: add_folder_schema,
            gate: ToolGate::Request("read_structure"),
            behavior: ToolBehavior::QueueOnlyRequest,
        },
        ToolDef {
            name: "request_backup_files",
            title: "Ask to back up files",
            description: "Ask Code Hangar to copy a project's or folder's files into the person's backup folder for AI requests. The files stay where they are; private files are never copied. No confirmation is needed: nothing is moved or deleted.",
            method: AgentMethod::RequestBackupFiles,
            input_schema: node_id_schema,
            gate: ToolGate::Request("execute_plan"),
            behavior: ToolBehavior::QueueOnlyRequest,
        },
        ToolDef {
            name: "request_move_to_recovery",
            title: "Ask to move files to the recovery folder",
            description: "Ask Code Hangar to back up a project's or folder's files and then move them to the person's recovery folder for AI requests. Nothing is deleted, and Recovery can put them back. The person confirms with a Windows question or in Code Hangar's request list.",
            method: AgentMethod::RequestMoveToRecovery,
            input_schema: node_id_schema,
            gate: ToolGate::Request("execute_plan"),
            behavior: ToolBehavior::QueueOnlyRequest,
        },
        ToolDef {
            name: "request_delete_files",
            title: "Ask to delete files",
            description: "Ask Code Hangar to delete a project's or folder's files: back up then delete, send to the Recycle Bin, or delete permanently. Files with secrets, files other projects use and files that are open always stay. Windows shows the person the exact list before anything is deleted, unless they chose to decide in Code Hangar's request list.",
            method: AgentMethod::RequestDeleteFiles,
            input_schema: delete_files_schema,
            gate: ToolGate::Request("execute_plan"),
            behavior: ToolBehavior::DestructiveRequest,
        },
        ToolDef {
            name: "request_setting_change",
            title: "Propose a backup or recovery folder",
            description: "Propose a new backup folder or recovery folder for AI requests. Windows shows the person the current and the new folder; nothing changes unless they say yes. Your permissions and Code Hangar's switches can't be changed this way.",
            method: AgentMethod::RequestSettingChange,
            input_schema: setting_change_schema,
            gate: ToolGate::Request("read_structure"),
            behavior: ToolBehavior::QueueOnlyRequest,
        },
    ]
}

/// The tools for requests from AI apps, which file a request and wait for its outcome.
const AI_REQUEST_TOOLS: [&str; 5] = [
    "request_add_folder",
    "request_backup_files",
    "request_move_to_recovery",
    "request_delete_files",
    "request_setting_change",
];

/// Of those, the ones the person may confirm in this app's own form.
/// None: adding a folder and a backup need no confirmation, so no form is sent.
/// Kept empty so the form path can't be reached.
const FORM_CONFIRMED_TOOLS: [&str; 0] = [];

/// How long a tool call waits for Code Hangar to finish an approved request.
const AI_REQUEST_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// Render one tool's JSON (name, title, description, schema, annotations). The
/// `title` and `annotations` are on-brand safety UX: a human-readable label and
/// machine-readable behavior hints (read-only / queue-only / non-destructive) so an
/// app and its user can reason about a tool before invoking it.
fn tool_json(tool: &ToolDef) -> Value {
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": tool.description,
        "inputSchema": (tool.input_schema)(),
        "annotations": tool.behavior.annotations(),
    })
}

/// The FULL catalog (every tool), unfiltered. Only the per-token-filtered
/// [`tool_definitions_for`] is served on the wire; this is used by tests to assert on
/// the complete catalog shape.
#[cfg(test)]
fn tool_definitions() -> Value {
    Value::Array(tools().iter().map(tool_json).collect())
}

/// The catalog FILTERED to what the held app can actually invoke, given its resolved
/// scopes and the tier toggles: the remaining non-cleanup `request_*` tools only
/// under total control, comment writes only with their scope, and reads only with
/// their read scope. An unresolved
/// (invalid/revoked) token leaves an empty tool catalog. This is a per-session UX
/// filter, not the gate — every call is still fully re-checked in `hangar-api`.
fn tool_definitions_for(ctx: &hangar_api::McpCatalogContext) -> Value {
    Value::Array(
        tools()
            .iter()
            .filter(|tool| tool.gate.visible_to(ctx))
            .map(tool_json)
            .collect(),
    )
}

fn method_for_tool(name: &str) -> Option<AgentMethod> {
    tools()
        .into_iter()
        .find(|tool| tool.name == name)
        .map(|tool| tool.method)
}

/// Map a dispatched [`AgentResponse`] to an MCP `tools/call` result. A refusal
/// (bad token, missing scope, write gate off, human-record boundary) is reported
/// as `isError: true` tool content — the MCP convention for an execution-level
/// failure — not as a JSON-RPC protocol error.
fn agent_response_to_tool_result(response: AgentResponse) -> Value {
    if response.ok {
        // On one line: laid out over many, the same JSON is about a quarter longer, and an app
        // shows its model only so much of an answer.
        let text = response
            .result
            .map(|value| value.to_string())
            .unwrap_or_default();
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": false
        })
    } else {
        let message = response
            .error
            .unwrap_or_else(|| "The request was refused.".to_string());
        json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true
        })
    }
}

/// The MCP server bound to one opened encrypted database and one authentication
/// token (the per-app secret minted at registration, supplied to the binary via
/// the environment). It owns the [`AppState`] for the life of the stdio session and
/// overwrites the token when the server is dropped.
pub struct ConnectedAppServer {
    state: AppState,
    token: WipedOnDrop<String>,
    /// The client said at `initialize` that it can show the person a form
    /// (`capabilities.elicitation`).
    elicitation: AtomicBool,
    /// Ids of the form requests this server sent (`elicitation/create`).
    form_requests: AtomicU64,
    /// How many reads are being answered beside the session's queue.
    reads_running: AtomicUsize,
    /// How long a tool call waits for the outcome of an AI request.
    outcome_wait: std::time::Duration,
}

/// The longest the server waits, when it ends, for the threads it left running.
pub const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl Drop for ConnectedAppServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// One answer from the person's form in the AI app.
enum FormAnswer {
    /// Accepted with the box ticked.
    Yes,
    /// Declined, cancelled, or accepted without the box ticked.
    No,
    /// No answer (the client errored or the stream ended): Code Hangar asks instead.
    NotAsked,
}

impl ConnectedAppServer {
    pub fn new(state: AppState, token: WipedOnDrop<String>) -> Self {
        Self {
            state,
            token,
            elicitation: AtomicBool::new(false),
            form_requests: AtomicU64::new(0),
            reads_running: AtomicUsize::new(0),
            outcome_wait: AI_REQUEST_WAIT,
        }
    }

    /// When the session ends: stop the threads the shared state left running (a scan a
    /// request started) and wait for them, at most
    /// [`SHUTDOWN_WAIT`], so none still uses the encrypted database while the process
    /// exits. Returns how many are still running. Safe to call more than once; dropping
    /// the server calls it too.
    pub fn shutdown(&self) -> usize {
        self.state.shutdown_background_work(SHUTDOWN_WAIT)
    }

    /// Serve a full session over the given reader/writer until EOF. Each inbound
    /// line is one JSON-RPC message; each response is one line. Notifications
    /// (no `id`) produce no output.
    ///
    /// Each line is read with a hard byte cap so a peer that streams bytes without
    /// a terminating newline cannot make us allocate without limit: we read at most
    /// `MAX_LINE_BYTES + 1` bytes per message, and a line that reaches the cap with
    /// no newline is reported as oversized and ends the session (rather than growing
    /// memory unbounded or risking a desync) — mirroring the fixed-buffer discipline
    /// of the named-pipe path.
    ///
    /// A read is answered on its own thread, so a slow one doesn't hold up the questions sent
    /// after it. Everything else keeps its place in the queue. The input ending doesn't stop
    /// the reads still running: their answers are sent first.
    pub fn serve(&self, input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
        // A message is written whole under this lock, so two answers never mix.
        let output = Mutex::new(output);
        std::thread::scope(|scope| self.serve_lines(input, &output, scope))
    }

    /// Answers a line on its own thread, when it only reads and fewer than
    /// [`READS_BESIDE_THE_QUEUE`] are being answered so. Otherwise it returns false and the
    /// line is answered in the queue.
    fn answer_beside<'scope, W: Write + Send>(
        &'scope self,
        line: &str,
        output: &'scope Mutex<W>,
        scope: &'scope std::thread::Scope<'scope, '_>,
    ) -> bool {
        let Some(id) = id_of_a_read(line) else {
            return false;
        };
        // Only this thread adds to the count, so it can't pass the limit between the two.
        if self.reads_running.load(Ordering::Acquire) >= READS_BESIDE_THE_QUEUE {
            return false;
        }
        self.reads_running.fetch_add(1, Ordering::AcqRel);
        let line = WipedOnDrop::new(line.to_string());
        let started = std::thread::Builder::new().spawn_scoped(scope, move || {
            if let Some(answer) = answer_even_if_it_fails(id, || self.handle_line(&line)) {
                // An app that hung up reads no more answers.
                let _ = write_line(&mut *locked(output), &answer);
            }
            // Only once it is written: an app that doesn't read its answers gets no more
            // threads than this.
            self.reads_running.fetch_sub(1, Ordering::AcqRel);
        });
        if started.is_err() {
            self.reads_running.fetch_sub(1, Ordering::AcqRel);
        }
        started.is_ok()
    }

    fn serve_lines<'scope, W: Write + Send>(
        &'scope self,
        mut input: impl BufRead,
        output: &'scope Mutex<W>,
        scope: &'scope std::thread::Scope<'scope, '_>,
    ) -> io::Result<()> {
        // A line may carry the session token or other private text: the buffer is
        // overwritten before each read and when serving ends.
        let mut raw = WipedOnDrop::new(Vec::new());
        loop {
            raw.zeroize();
            let read = (&mut input)
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut raw)?;
            if read == 0 {
                return Ok(()); // EOF
            }
            // Hit the cap without a terminating newline: oversized or never-ending
            // message. Report it once and end the session.
            if raw.len() > MAX_LINE_BYTES && raw.last() != Some(&b'\n') {
                write_line(
                    &mut *locked(output),
                    &error_response(
                        Value::Null,
                        INVALID_REQUEST,
                        "Request exceeds the maximum message size.",
                    ),
                )?;
                return Ok(());
            }
            let line = match std::str::from_utf8(&raw) {
                Ok(text) => text.trim_end_matches(['\r', '\n']),
                Err(_) => {
                    write_line(
                        &mut *locked(output),
                        &error_response(Value::Null, PARSE_ERROR, "Request was not valid UTF-8."),
                    )?;
                    continue;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            if self.answer_beside(line, output, scope) {
                continue;
            }
            let response = {
                let mut ask = |message: &str| self.ask_in_form(&mut input, output, message);
                self.handle_line_with(line, &mut ask)
            };
            if let Some(response) = response {
                write_line(&mut *locked(output), &response)?;
            }
        }
    }

    /// Ask the person in the AI app's own form (MCP `elicitation/create`) and wait for the
    /// answer to this exact request id. The model never sees or answers this: only the
    /// client's JSON-RPC response to our own id counts. Other messages that arrive while
    /// waiting get an error (requests) or are dropped (notifications).
    fn ask_in_form(
        &self,
        input: &mut impl BufRead,
        output: &Mutex<impl Write>,
        message: &str,
    ) -> FormAnswer {
        let number = self.form_requests.fetch_add(1, Ordering::Relaxed) + 1;
        let id = Value::String(format!("code-hangar-confirm-{number}"));
        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "elicitation/create",
            "params": {
                "message": message,
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "confirm": {
                            "type": "boolean",
                            "title": "Yes, go ahead",
                            "description": "Tick to let Code Hangar do this now."
                        }
                    },
                    "required": ["confirm"]
                }
            }
        });
        if write_line(&mut *locked(output), &request.to_string()).is_err() {
            return FormAnswer::NotAsked;
        }
        let mut raw = WipedOnDrop::new(Vec::new());
        loop {
            raw.zeroize();
            let read = match (&mut *input)
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut raw)
            {
                Ok(read) => read,
                Err(_) => return FormAnswer::NotAsked,
            };
            if read == 0 || raw.len() > MAX_LINE_BYTES {
                return FormAnswer::NotAsked;
            }
            let Ok(text) = std::str::from_utf8(&raw) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
                continue;
            };
            if value.get("method").is_none() && value.get("id") == Some(&id) {
                let Some(result) = value.get("result") else {
                    return FormAnswer::NotAsked;
                };
                let accepted = result.get("action").and_then(Value::as_str) == Some("accept")
                    && result
                        .get("content")
                        .and_then(|content| content.get("confirm"))
                        .and_then(Value::as_bool)
                        == Some(true);
                return if accepted {
                    FormAnswer::Yes
                } else {
                    FormAnswer::No
                };
            }
            if let (Some(other), Some(_)) = (value.get("id"), value.get("method")) {
                let busy = error_response(
                    other.clone(),
                    INVALID_REQUEST,
                    "Code Hangar is waiting for the person's answer in the confirmation form.",
                );
                if write_line(&mut *locked(output), &busy).is_err() {
                    return FormAnswer::NotAsked;
                }
            }
        }
    }

    /// Serve over the process's real stdin/stdout. stdout is reserved for the
    /// JSON-RPC stream; callers must route logs to stderr.
    pub fn run_stdio(&self) -> io::Result<()> {
        let stdin = io::stdin();
        self.serve(stdin.lock(), io::stdout())
    }

    /// Handle one JSON-RPC line. Returns `Some(json)` to send back, or `None` for
    /// a notification (a message with no `id`), which gets no response. With no form
    /// available, requests the person may confirm in a form are confirmed in Code Hangar.
    pub fn handle_line(&self, line: &str) -> Option<String> {
        self.handle_line_with(line, &mut |_| FormAnswer::NotAsked)
    }

    fn handle_line_with(
        &self,
        line: &str,
        ask: &mut dyn FnMut(&str) -> FormAnswer,
    ) -> Option<String> {
        #[cfg(test)]
        tests::made_up_read(line);
        if line.len() > MAX_LINE_BYTES {
            return Some(error_response(
                Value::Null,
                INVALID_REQUEST,
                "Request exceeds the maximum message size.",
            ));
        }
        let mut message = match serde_json::from_str(line) {
            Ok(value) => WipedJson::new(value),
            Err(error) => {
                return Some(error_response(
                    Value::Null,
                    PARSE_ERROR,
                    &format!("Parse error: {error}"),
                ))
            }
        };

        // A top-level array is a JSON-RPC batch. We serve one message per line and
        // do not support batching, so fail the peer fast with an explicit error
        // rather than silently dropping it (which would hang a batching client).
        if message.is_array() {
            return Some(error_response(
                Value::Null,
                INVALID_REQUEST,
                "Batch requests are not supported; send one JSON-RPC message per line.",
            ));
        }

        // A request carries an `id`; a notification omits it and is never answered.
        let id = message.get("id")?.clone();
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // Moved out, not copied: private text an app sends exists once, and is overwritten
        // below.
        let mut params = WipedJson::new(
            message
                .get_mut("params")
                .map(Value::take)
                .unwrap_or(Value::Null),
        );

        let response = match method.as_str() {
            "initialize" => success_response(id, self.initialize_result(&params)),
            "ping" => success_response(id, json!({})),
            "tools/list" => success_response(id, json!({ "tools": self.visible_tools() })),
            "tools/call" => self.tools_call(id, &mut params, ask),
            // The resources capability is advertised but holds none: the tools cover
            // the same reads.
            "resources/list" => success_response(id, json!({ "resources": [] })),
            "resources/templates/list" => success_response(id, json!({ "resourceTemplates": [] })),
            "prompts/list" => success_response(id, json!({ "prompts": [] })),
            // The resources capability is advertised but exposes no readable resource,
            // so any concrete URI is "resource not found" (MCP -32002) rather than
            // "method not found" (-32601): the method exists, the resource does not.
            "resources/read" => error_response(
                id,
                RESOURCE_NOT_FOUND,
                "No readable resources are exposed; use the comment and context tools.",
            ),
            other => error_response(id, METHOD_NOT_FOUND, &format!("Method not found: {other}")),
        };
        Some(response)
    }

    /// The advertised catalog, filtered to what this session's app token can invoke.
    /// Resolving the context is a read-only lookup; if it fails (DB error) we fall
    /// back to an empty tool catalog rather than leaking the full catalog.
    fn visible_tools(&self) -> Value {
        match hangar_api::mcp_catalog_context(&self.state, &self.token) {
            Ok(ctx) => tool_definitions_for(&ctx),
            // Fail closed: advertise as if the token did not resolve (empty catalog).
            Err(_) => tool_definitions_for(&hangar_api::McpCatalogContext {
                scopes: None,
                pause_all_ai_changes: true,
                comment_write_enabled: false,
                total_control_enabled: false,
            }),
        }
    }

    /// Negotiate the protocol version: echo the client's offered `protocolVersion`
    /// when we implement it (so a newer client keeps its revision), otherwise answer
    /// with our latest. Stdio remains one JSON-RPC message per line; batch arrays
    /// are explicitly rejected and no batch capability is advertised.
    fn initialize_result(&self, params: &Value) -> Value {
        // Whether the client can show the person a form (MCP elicitation).
        self.elicitation.store(
            params
                .get("capabilities")
                .and_then(|capabilities| capabilities.get("elicitation"))
                .is_some_and(Value::is_object),
            Ordering::Relaxed,
        );
        let offered = params.get("protocolVersion").and_then(Value::as_str);
        let protocol_version = match offered {
            Some(offered) if SUPPORTED_PROTOCOL_VERSIONS.contains(&offered) => offered,
            _ => LATEST_PROTOCOL_VERSION,
        };
        json!({
            "protocolVersion": protocol_version,
            "capabilities": {
                "tools": {},
                "resources": {}
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            },
            "instructions": "Code Hangar lets you work with the projects the person gave this app, as they can in Code Hangar. list_app_actions lists every action you may call and the permission each needs; call one with call_app_action. You can read project lists, folders, file links, notes and, with the read_body permission, file contents; private files such as .env or keys stay hidden unless the person says yes. Changes run only while the person has \"Let AI apps make changes\" on, and moves, deletes, keys and private files wait for the person's own yes. Comments need \"Let AI apps write comments\". You only see the projects the person gave this app."
        })
    }

    /// Takes the tool's arguments out of `params` (never a copy); a request that isn't
    /// dispatched has its arguments overwritten here.
    fn tools_call(
        &self,
        id: Value,
        params: &mut Value,
        ask: &mut dyn FnMut(&str) -> FormAnswer,
    ) -> String {
        // `params` must be a JSON object carrying at least `name`. A non-object (array,
        // string, number, null) is a malformed request — return -32602 with a clear
        // hint rather than the misleading "Unknown tool: " that a bare name lookup on a
        // non-object would otherwise produce.
        let Some(params) = params.as_object_mut() else {
            return error_response(
                id,
                INVALID_PARAMS,
                "params must be an object with a name field.",
            );
        };
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let method = match method_for_tool(name) {
            Some(method) => method,
            None => {
                // The arguments stay in `params`, which the caller overwrites.
                return error_response(id, INVALID_PARAMS, &format!("Unknown tool: {name}"));
            }
        };
        let ai_request_tool = AI_REQUEST_TOOLS.contains(&name);
        let form_confirmed = FORM_CONFIRMED_TOOLS.contains(&name);
        let app_action_tool = name == "call_app_action";
        let arguments = params.remove("arguments").unwrap_or_else(|| json!({}));
        let request = AgentRequest {
            protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
            request_id: request_id_label(&id),
            // The dispatcher overwrites this short-lived copy on every exit; the
            // session-owned token is also zeroized when the server is dropped.
            token: Some(self.token.as_str().to_owned()),
            method,
            params: arguments,
        };
        let response = hangar_api::dispatch_agent_request(&self.state, request);
        if ai_request_tool && response.ok {
            if let Some(filed) = response.result.clone() {
                return success_response(id, self.follow_ai_request(filed, form_confirmed, ask));
            }
        }
        // A change through call_app_action is queued for the running desktop: wait for
        // it and report what Code Hangar did.
        if app_action_tool && response.ok {
            if let Some(filed) = response.result.clone().filter(|result| {
                result.get("status").and_then(Value::as_str) == Some("queued")
                    && matches!(
                        result.get("kind").and_then(Value::as_str),
                        Some("ai_action" | "ai_move" | "ai_delete")
                    )
            }) {
                return success_response(id, self.follow_ai_request(filed, false, ask));
            }
        }
        success_response(id, agent_response_to_tool_result(response))
    }

    /// After a request is filed: ask the person in this app's form
    /// when allowed and possible, then wait for Code Hangar's outcome and report it.
    fn follow_ai_request(
        &self,
        filed: Value,
        form_confirmed: bool,
        ask: &mut dyn FnMut(&str) -> FormAnswer,
    ) -> Value {
        let Some(request_id) = filed.get("requestId").and_then(Value::as_i64) else {
            return agent_text(&filed, false);
        };
        // A permanent delete waits in the person's list, for as long as they take: say so
        // now instead of waiting.
        if filed.get("waitsForPerson").and_then(Value::as_bool) == Some(true) {
            return agent_text(&filed, false);
        }
        let token = self.token.as_str();
        if form_confirmed
            && self.elicitation.load(Ordering::Relaxed)
            && hangar_api::ai_app_answer(
                &self.state,
                token,
                request_id,
                hangar_api::AiAppAnswer::Asking,
            )
            .unwrap_or(false)
        {
            let summary = filed
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Let Code Hangar do this?");
            let gains = if filed.get("kind").and_then(Value::as_str) == Some("ai_add_folder") {
                " This app will also be able to see the new project and ask to back up, move or delete its files; each of those is asked again."
            } else {
                ""
            };
            let message = format!(
                "Code Hangar: {summary}?\n\nThis only reads and copies your files. Nothing is moved or deleted now.{gains}"
            );
            let answer = match ask(&message) {
                FormAnswer::Yes => hangar_api::AiAppAnswer::Accepted,
                FormAnswer::No => hangar_api::AiAppAnswer::Declined,
                FormAnswer::NotAsked => hangar_api::AiAppAnswer::NotAsked,
            };
            let _ = hangar_api::ai_app_answer(&self.state, token, request_id, answer);
        }
        let started = std::time::Instant::now();
        let outcome = loop {
            let outcome = hangar_api::ai_request_outcome(&self.state, token, request_id)
                .unwrap_or_else(|error| json!({ "status": "unknown", "error": error }));
            let waiting = matches!(
                outcome.get("status").and_then(Value::as_str),
                Some("pending" | "processing")
            );
            if !waiting || started.elapsed() >= self.outcome_wait {
                break outcome;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        };
        let status = outcome
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let app_action = filed.get("kind").and_then(Value::as_str) == Some("ai_action");
        let note = match (status, app_action) {
            ("approved", true) => "Done: Code Hangar did it. The result is under outcome.result.",
            ("rejected", true) => "Not done: Code Hangar couldn't do it, for the reason in the outcome. Nothing changed.",
            ("pending" | "processing", true) => "Not done yet: Code Hangar must be open on this PC. Follow it with list_my_requests.",
            ("approved", false) => "Done: the person confirmed it and Code Hangar did it.",
            ("rejected", false) => "Not done: the person said no, or Code Hangar couldn't do it safely. Nothing changed.",
            ("pending" | "processing", false) => "Still waiting for the person. Code Hangar must be open; follow it with list_my_requests.",
            _ => "Code Hangar couldn't report the outcome; follow it with list_my_requests.",
        };
        // A private read the person just allowed: read it now and return the contents
        // directly. They are never queued or stored.
        if status == "approved" {
            if let Some(retry) = filed.get("retry").cloned() {
                let response = hangar_api::dispatch_agent_request(
                    &self.state,
                    AgentRequest {
                        protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                        request_id: "code-hangar-private-retry".to_string(),
                        token: Some(self.token.as_str().to_string()),
                        method: AgentMethod::AppAction,
                        params: retry,
                    },
                );
                return agent_response_to_tool_result(response);
            }
        }
        let mut report = filed;
        report["outcome"] = outcome;
        report["note"] = Value::String(note.to_string());
        agent_text(&report, false)
    }
}

fn agent_text(value: &Value, is_error: bool) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": value.to_string()
        }],
        "isError": is_error
    })
}

/// How many reads are answered beside the session's queue at once. One more is answered in the
/// queue, so whatever comes after it waits.
const READS_BESIDE_THE_QUEUE: usize = 4;

/// The id of a tool call that only reads: it changes nothing, asks nobody and isn't handed to
/// the running desktop. `None` for every other message.
fn id_of_a_read(line: &str) -> Option<Value> {
    let message = WipedJson::new(serde_json::from_str(line).ok()?);
    let text = |at: &str| {
        message
            .pointer(at)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let reads = text("/method") == "tools/call"
        && match text("/params/name") {
            "call_app_action" => {
                hangar_api::ai_client_surface::only_reads(text("/params/arguments/action"))
            }
            name => tools()
                .iter()
                .any(|tool| tool.name == name && tool.behavior == ToolBehavior::ReadOnly),
        };
    message.get("id").filter(|_| reads).cloned()
}

/// A read that fails inside (a panic) still gets an answer. Without one the app would wait for
/// it for ever: the session goes on, so it never sees the connection close.
fn answer_even_if_it_fails(id: Value, answer: impl FnOnce() -> Option<String>) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(answer)).unwrap_or_else(|_| {
        Some(error_response(
            id,
            INTERNAL_ERROR,
            "Code Hangar couldn't answer this. Nothing was changed.",
        ))
    })
}

fn locked<W>(output: &Mutex<W>) -> MutexGuard<'_, W> {
    output.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_line(output: &mut impl Write, response: &str) -> io::Result<()> {
    output.write_all(response.as_bytes())?;
    output.write_all(b"\n")?;
    output.flush()
}

fn success_response(id: Value, result: Value) -> String {
    let answer = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
    if answer.len() <= hangar_agent::MAX_RESPONSE_BYTES {
        return answer;
    }
    // An app that gets more than it accepts in one message drops the connection.
    let refusal = format!(
        "That answer is too large to send ({} MB; the most is {} MB), so it was left out. Ask for less: a smaller limit, one folder or one file.",
        answer.len().div_ceil(1024 * 1024),
        hangar_agent::MAX_RESPONSE_BYTES / (1024 * 1024)
    );
    let result = json!({ "content": [{ "type": "text", "text": refusal }], "isError": true });
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_response(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn request_id_label(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset_json_wipe_audit() {
        JSON_WIPE_AUDIT.with(|audit| audit.set((0, true)));
    }

    fn assert_json_wipes(expected_count: usize) {
        JSON_WIPE_AUDIT.with(|audit| {
            let (count, all_strings_wiped) = audit.get();
            assert_eq!(count, expected_count, "unexpected parsed JSON wipe count");
            assert!(
                all_strings_wiped,
                "a parsed JSON tree was dropped before all string values were wiped"
            );
        });
    }

    fn parse(response: &str) -> Value {
        serde_json::from_str(response).expect("valid JSON-RPC response")
    }

    #[test]
    fn only_calls_that_just_read_are_answered_beside_each_other() {
        let line = |method: &str, name: &str, arguments: Value| {
            json!({ "jsonrpc": "2.0", "id": 1, "method": method,
                    "params": { "name": name, "arguments": arguments } })
            .to_string()
        };
        let action = |name: &str| line("tools/call", "call_app_action", json!({ "action": name }));
        for read in [
            line("tools/call", "list_project_nav", json!({})),
            action("project_recoverable_summary"),
        ] {
            assert_eq!(id_of_a_read(&read), Some(json!(1)), "{read}");
        }
        for queued in [
            line("tools/call", "request_delete_files", json!({})),
            line("tools/call", "add_comment", json!({})),
            line("tools/list", "list_project_nav", json!({})),
            line("tools/call", "no_such_tool", json!({})),
            action("mark_project_reviewed"),
            action("mutation_move_start"),
            action("file_reveal"),
            action("show_project"),
            // Answered by the running desktop.
            action("standalone_read"),
            action("ai_provider_models"),
            action("no_such_action"),
            "not json".to_string(),
            line("tools/call", "list_project_nav", json!({})).replace("\"id\":1,", ""),
        ] {
            assert_eq!(id_of_a_read(&queued), None, "{queued}");
        }
    }

    /// More reads than run at once, and the input ending at once: each is answered, on its
    /// own whole line.
    #[test]
    fn every_read_is_answered_whole_after_the_input_ends() {
        let script: String = (0..40)
            .map(|id| {
                json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                        "params": { "name": "list_catalog", "arguments": {} } })
                .to_string()
                    + "\n"
            })
            .collect();
        let mut output = Vec::new();
        server()
            .serve(io::Cursor::new(script), &mut output)
            .unwrap();
        let mut ids: Vec<i64> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| parse(line)["id"].as_i64().unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (0..40).collect::<Vec<_>>());
    }

    /// A slow read holds up nothing sent after it, and one that fails inside is answered too,
    /// with the session going on. (Which read does what: see `tests::made_up_read`.)
    #[test]
    fn a_slow_or_failing_read_holds_up_nothing_else() {
        struct Seen(Vec<u8>);
        impl Write for Seen {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                if String::from_utf8_lossy(&self.0).contains("\"id\":\"ping\"") {
                    PING_ANSWERED.store(true, Ordering::Release);
                }
                Ok(())
            }
        }
        let read = |id: &str| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": { "name": "list_catalog", "arguments": {} } })
            .to_string()
        };
        let script = [
            read(WAITS_FOR_THE_PING),
            read(FAILS_INSIDE),
            json!({ "jsonrpc": "2.0", "id": "ping", "method": "ping" }).to_string(),
            read("after"),
        ]
        .join("\n");
        let mut output = Seen(Vec::new());
        server()
            .serve(io::Cursor::new(script), &mut output)
            .unwrap();
        let answers: Vec<Value> = String::from_utf8(output.0)
            .unwrap()
            .lines()
            .map(parse)
            .collect();
        let at = |id: &str| answers.iter().position(|answer| answer["id"] == id);
        assert_eq!(answers.len(), 4, "{answers:?}");
        assert!(at("ping") < at(WAITS_FOR_THE_PING), "{answers:?}");
        let failed = &answers[at(FAILS_INSIDE).unwrap()];
        assert_eq!(failed["error"]["code"], INTERNAL_ERROR);
        assert!(at("after").is_some());
    }

    const WAITS_FOR_THE_PING: &str = "waits for the ping";
    const FAILS_INSIDE: &str = "fails inside";
    static PING_ANSWERED: AtomicBool = AtomicBool::new(false);

    /// Makes a read slow, or fail, by its id.
    pub(super) fn made_up_read(line: &str) {
        if line.contains(FAILS_INSIDE) {
            panic!("a made-up failure inside a read");
        }
        if line.contains(WAITS_FOR_THE_PING) {
            let started = std::time::Instant::now();
            while !PING_ANSWERED.load(Ordering::Acquire)
                && started.elapsed() < std::time::Duration::from_secs(10)
            {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn an_answer_too_large_to_send_is_refused_instead() {
        let text = |bytes: usize| success_response(json!(7), json!({ "text": "a".repeat(bytes) }));
        assert!(text(1024 * 1024).len() > 1024 * 1024);
        let refused = text(hangar_agent::MAX_RESPONSE_BYTES);
        assert!(refused.len() < 1_000);
        let refused = parse(&refused);
        assert_eq!(refused["id"], 7);
        assert_eq!(refused["result"]["isError"], true);
        assert!(refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("too large to send"));
    }

    fn server() -> ConnectedAppServer {
        ConnectedAppServer::new(
            AppState::memory().unwrap(),
            WipedOnDrop::new("unused-token".to_string()),
        )
    }

    /// A catalog context that resolves EVERY scope with every write gate open — the
    /// widest advertised set, used to assert on the full catalog shape without a
    /// registered token (registration needs the Windows named pipe).
    fn full_ctx() -> hangar_api::McpCatalogContext {
        hangar_api::McpCatalogContext {
            scopes: Some(vec![
                "comments_read".to_string(),
                "comments_write".to_string(),
                "read_structure".to_string(),
                "read_graph".to_string(),
                "history_search".to_string(),
                "execute_plan".to_string(),
            ]),
            pause_all_ai_changes: false,
            comment_write_enabled: true,
            total_control_enabled: true,
        }
    }

    fn names_of(catalog: &Value) -> Vec<String> {
        catalog
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn initialize_advertises_tools_and_identity() {
        let response = parse(
            &server()
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
                .unwrap(),
        );
        assert_eq!(response["id"], 1);
        // No client version offered -> our latest supported.
        assert_eq!(
            response["result"]["protocolVersion"],
            LATEST_PROTOCOL_VERSION
        );
        assert_eq!(response["result"]["serverInfo"]["name"], "code-hangar");
        assert!(response["result"]["capabilities"]["tools"].is_object());
        assert!(!response["result"]["capabilities"]["tools"]
            .as_object()
            .unwrap()
            .contains_key("listChanged"));
    }

    #[test]
    fn initialize_negotiates_the_protocol_version() {
        assert_eq!(
            SUPPORTED_PROTOCOL_VERSIONS,
            ["2025-06-18", "2025-03-26", "2024-11-05"]
        );
        // A supported version the client offers is echoed back (client keeps its rev).
        for offered in SUPPORTED_PROTOCOL_VERSIONS {
            let response = parse(
                &server()
                    .handle_line(&format!(
                        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{offered}"}}}}"#
                    ))
                    .unwrap(),
            );
            assert_eq!(response["result"]["protocolVersion"], offered);
        }
        // An unsupported/older version falls back to our latest.
        let response = parse(
            &server()
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
                )
                .unwrap(),
        );
        assert_eq!(
            response["result"]["protocolVersion"],
            LATEST_PROTOCOL_VERSION
        );
    }

    #[test]
    fn full_catalog_covers_the_surface_with_no_delete_or_body_and_carries_metadata() {
        let catalog = tool_definitions_for(&full_ctx());
        let names = names_of(&catalog);
        assert!(names.contains(&"list_comments".to_string()));
        assert!(names.contains(&"add_comment".to_string()));
        assert!(names.contains(&"edit_comment".to_string()));
        assert!(names.contains(&"get_project_context".to_string()));
        // The discovery surface + own-request list + non-cleanup queue-only requests.
        for expected in [
            "list_catalog",
            "list_context_files",
            "list_project_nav",
            "explain_folder",
            "project_git_status",
            "list_adapters",
            "list_my_requests",
            "get_project_graph",
            "node_relationships",
            "list_orphan_assets",
            "node_orphan_status",
            "list_duplicate_candidates",
            "confirm_duplicate_group",
            "search_sessions",
            "request_comment_change",
            "get_ai_request_settings",
            "request_add_folder",
            "request_backup_files",
            "request_move_to_recovery",
            "request_delete_files",
            "request_setting_change",
            "list_app_actions",
            "call_app_action",
        ] {
            assert!(names.contains(&expected.to_string()), "missing: {expected}");
        }
        // request_file_access is retired from the MCP catalog for v1 (its approval
        // minted a read grant no MCP tool could redeem) — never advertised again.
        assert!(!names.iter().any(|name| name == "request_file_access"));
        // No comment-deletion tool, and no tool of its own for file contents, is ever advertised
        // (contents go through an app action that needs `read_body`). The one delete tool only
        // files a request the person confirms (docs/ai-apps-reference.md).
        assert!(!names
            .iter()
            .any(|name| name.contains("delete") && name != "request_delete_files"));
        assert!(!names.iter().any(|name| name.contains("body")));
        assert!(!names.iter().any(|name| name.contains("read_body")));
        for retired in [
            "request_backup_protected",
            "request_move_to_holding",
            "request_permanent_delete",
            "request_final_remove",
        ] {
            assert!(!names.contains(&retired.to_string()), "{retired}");
            assert!(method_for_tool(retired).is_none(), "{retired}");
        }

        // Every advertised tool carries a title and annotations (Fix 6): reads are
        // readOnlyHint:true; request_* are readOnly/destructive/idempotent all false
        // (they only file a request); comment writes are readOnly:false + destructive:false.
        for tool in catalog.as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(
                tool["title"].as_str().is_some_and(|t| !t.is_empty()),
                "tool {name} has no title"
            );
            let ann = &tool["annotations"];
            assert!(ann.is_object(), "tool {name} has no annotations");
            if name == "request_delete_files" {
                // Honest to the client: an approved request deletes files.
                assert_eq!(ann["readOnlyHint"], false, "{name}");
                assert_eq!(ann["destructiveHint"], true, "{name}");
                assert_eq!(ann["idempotentHint"], false, "{name}");
            } else if name.starts_with("request_") {
                assert_eq!(ann["readOnlyHint"], false, "{name}");
                assert_eq!(ann["destructiveHint"], false, "{name}");
                assert_eq!(ann["idempotentHint"], false, "{name}");
            } else if name == "add_comment" || name == "edit_comment" || name == "call_app_action" {
                assert_eq!(ann["readOnlyHint"], false, "{name}");
                assert_eq!(ann["destructiveHint"], false, "{name}");
            } else {
                assert_eq!(ann["readOnlyHint"], true, "{name}");
            }
            // additionalProperties:false is preserved on every input schema.
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
        }

        // Belt-and-suspenders: no advertised tool maps to a body/plan/mutation method.
        for tool in tools() {
            assert!(
                !matches!(
                    tool.method,
                    AgentMethod::AgentReadBody | AgentMethod::AgentPlanBuild
                ),
                "tool {} maps to a forbidden method",
                tool.name
            );
        }
    }

    #[test]
    fn comment_tools_require_an_exact_project_and_node_membership() {
        for name in ["list_comments", "add_comment"] {
            let definition = tools()
                .into_iter()
                .find(|tool| tool.name == name)
                .expect("comment tool");
            let schema = (definition.input_schema)();
            let required = schema["required"].as_array().unwrap();
            assert!(required.contains(&json!("projectId")), "{name}");
            assert!(required.contains(&json!("nodeId")), "{name}");
            assert_eq!(schema["additionalProperties"], false, "{name}");
        }
        let add = add_comment_schema();
        assert!(add["required"].as_array().unwrap().contains(&json!("body")));
    }

    #[test]
    fn project_graph_schema_advertises_the_authenticated_resource_bounds() {
        let definition = tools()
            .into_iter()
            .find(|tool| tool.name == "get_project_graph")
            .expect("get_project_graph tool");
        let schema = (definition.input_schema)();
        let limit = &schema["properties"]["limit"];

        assert_eq!(limit["minimum"], 25);
        assert_eq!(limit["maximum"], 1_000);
    }

    #[test]
    fn membership_sensitive_node_tools_require_project_and_node_ids() {
        for name in ["node_relationships", "node_orphan_status"] {
            let definition = tools()
                .into_iter()
                .find(|tool| tool.name == name)
                .unwrap_or_else(|| panic!("{name} tool"));
            let schema = (definition.input_schema)();
            let required = schema["required"].as_array().expect("required array");

            assert!(required.iter().any(|value| value == "projectId"), "{name}");
            assert!(required.iter().any(|value| value == "nodeId"), "{name}");
            assert_eq!(required.len(), 2, "{name}");
            assert_eq!(schema["additionalProperties"], false, "{name}");
        }
    }

    #[test]
    fn tools_list_is_scope_and_tier_aware() {
        // An unresolved token (no scopes, toggles off): an empty tool catalog,
        // with NONE of the scoped reads or any request_/write tool.
        let none = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: None,
            pause_all_ai_changes: true,
            comment_write_enabled: false,
            total_control_enabled: false,
        }));
        assert!(
            none.is_empty(),
            "unknown token must see no scoped tools, got {none:?}"
        );

        // read_structure alone: the structure reads (incl. list_my_requests) but no
        // graph read, no comment write, no request_ tool.
        let structure = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: Some(vec!["read_structure".to_string()]),
            pause_all_ai_changes: false,
            comment_write_enabled: false,
            total_control_enabled: false,
        }));
        assert!(structure.contains(&"list_catalog".to_string()));
        assert!(structure.contains(&"list_my_requests".to_string()));
        assert!(!structure.contains(&"get_project_graph".to_string()));
        assert!(!structure.contains(&"add_comment".to_string()));
        assert!(!structure.iter().any(|n| n.starts_with("request_")));

        // comments_write surfaces the write tools; request_comment_change stays hidden
        // until total control is ON.
        let cw_no_tc = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: Some(vec!["comments_write".to_string()]),
            pause_all_ai_changes: false,
            comment_write_enabled: true,
            total_control_enabled: false,
        }));
        assert!(cw_no_tc.contains(&"add_comment".to_string()));
        assert!(cw_no_tc.contains(&"edit_comment".to_string()));
        assert!(!cw_no_tc.contains(&"request_comment_change".to_string()));
        let cw_tc = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: Some(vec!["comments_write".to_string()]),
            pause_all_ai_changes: false,
            comment_write_enabled: true,
            total_control_enabled: true,
        }));
        assert!(cw_tc.contains(&"request_comment_change".to_string()));
        let cw_direct_off = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: Some(vec!["comments_write".to_string()]),
            pause_all_ai_changes: false,
            comment_write_enabled: false,
            total_control_enabled: true,
        }));
        assert!(!cw_direct_off.contains(&"add_comment".to_string()));
        assert!(!cw_direct_off.contains(&"edit_comment".to_string()));
        assert!(cw_direct_off.contains(&"request_comment_change".to_string()));

        // Pause is a catalog-level panic switch for every write/request, while
        // read tools remain useful for inspection and recovery.
        let paused = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
            scopes: full_ctx().scopes,
            pause_all_ai_changes: true,
            comment_write_enabled: true,
            total_control_enabled: true,
        }));
        assert!(paused.contains(&"list_catalog".to_string()));
        assert!(paused.contains(&"list_comments".to_string()));
        for unavailable in ["add_comment", "edit_comment", "request_comment_change"] {
            assert!(!paused.contains(&unavailable.to_string()), "{unavailable}");
        }

        // No scope or policy combination can surface a legacy cleanup request.
        // Cleanup automation must enter through the CLI's typed inspection
        // capability and idempotent request-review path.
        for total_control_enabled in [false, true] {
            let plan = names_of(&tool_definitions_for(&hangar_api::McpCatalogContext {
                scopes: Some(vec!["execute_plan".to_string()]),
                pause_all_ai_changes: false,
                comment_write_enabled: false,
                total_control_enabled,
            }));
            for retired in [
                "request_backup_protected",
                "request_move_to_holding",
                "request_permanent_delete",
                "request_final_remove",
            ] {
                assert!(!plan.contains(&retired.to_string()), "{retired}");
            }
        }

        // The full catalog stays in sync with the FULL context (no tool is
        // permanently orphaned by the filter).
        assert_eq!(
            names_of(&tool_definitions()).len(),
            names_of(&tool_definitions_for(&full_ctx())).len()
        );
    }

    #[test]
    fn notification_without_id_gets_no_response() {
        reset_json_wipe_audit();
        assert!(server()
            .handle_line(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{"marker":"synthetic-wipe-marker"}}"#,
            )
            .is_none());
        assert_json_wipes(1);
    }

    #[test]
    fn normal_tool_call_wipes_both_message_and_moved_params() {
        reset_json_wipe_audit();
        let response = parse(
            &server()
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"synthetic-unknown-tool-marker","arguments":{}}}"#,
                )
                .unwrap(),
        );

        assert_eq!(response["error"]["code"], INVALID_PARAMS);
        assert_json_wipes(2);
    }

    #[test]
    fn unknown_method_is_method_not_found() {
        let response = parse(
            &server()
                .handle_line(r#"{"jsonrpc":"2.0","id":9,"method":"does/not/exist"}"#)
                .unwrap(),
        );
        assert_eq!(response["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn unknown_tool_is_invalid_params() {
        let response = parse(
            &server()
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#,
                )
                .unwrap(),
        );
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn cli_revocation_guest_method_is_not_an_mcp_tool() {
        for name in ["cli_revocation_verify", "revocation_verify"] {
            assert!(method_for_tool(name).is_none(), "{name}");
            let call = json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {"name": name, "arguments": {}},
            });
            let response = parse(&server().handle_line(&call.to_string()).unwrap());
            assert_eq!(response["error"]["code"], INVALID_PARAMS, "{name}");
            assert!(
                response["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown tool"),
                "{name}"
            );
        }
        assert!(tools()
            .iter()
            .all(|tool| tool.method != AgentMethod::CliRevocationVerify));
    }

    #[test]
    fn retired_body_and_cleanup_requests_are_not_dispatchable_tools() {
        // These backend AgentMethod variants may still serve native/manual
        // compatibility paths, but no raw MCP tool name can select them.
        for name in [
            "request_file_access",
            "request_backup_protected",
            "request_move_to_holding",
            "request_permanent_delete",
            "request_final_remove",
        ] {
            assert!(method_for_tool(name).is_none(), "{name}");
            let call = json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {"name": name, "arguments": {"nodeId": 1, "entryId": 1}},
            });
            let response = parse(&server().handle_line(&call.to_string()).unwrap());
            assert_eq!(response["error"]["code"], INVALID_PARAMS, "{name}");
            assert!(
                response["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown tool"),
                "{name}"
            );
        }
    }

    /// Review & clean's delete modes (Back up then delete, the Recycle Bin and
    /// Delete permanently with no backup) are only for the person in the app:
    /// no tool is named for them, no tool's method reaches them, and calling
    /// such a name over the wire is an unknown tool.
    #[test]
    fn no_tool_or_request_maps_to_review_delete() {
        let delete_names = [
            "recycle",
            "recycle_bin",
            "send_to_recycle_bin",
            "request_recycle",
            "delete_after_backup",
            "delete_no_backup",
            "delete_without_backup",
            "review_delete",
            "request_review_delete",
            "request_delete",
        ];
        for tool in tools() {
            let name = tool.name.to_ascii_lowercase();
            assert!(!name.contains("recycle"), "{name}");
            assert!(!name.contains("review_delete"), "{name}");
            assert!(!name.contains("backup_then_delete"), "{name}");
            assert!(!name.contains("delete_after_backup"), "{name}");
            assert!(!name.contains("delete_no_backup"), "{name}");
            assert!(!name.contains("without_backup"), "{name}");
            // Only the v2 delete request may mention the Recycle Bin: it is one of the
            // ways the person can choose to confirm.
            if name != "request_delete_files" {
                let description = tool.description.to_ascii_lowercase();
                assert!(!description.contains("recycle bin"), "{name}");
            }
        }
        for name in delete_names {
            assert!(method_for_tool(name).is_none(), "{name}");
            let call = json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {"name": name, "arguments": {"nodeId": 1}},
            });
            let response = parse(&server().handle_line(&call.to_string()).unwrap());
            assert_eq!(response["error"]["code"], INVALID_PARAMS, "{name}");
        }
    }

    /// A private read through the MCP tool: the call waits while the desktop asks the
    /// person, and after a Yes the same call returns the contents.
    #[test]
    fn a_private_read_returns_the_contents_after_the_persons_yes() {
        let folder = std::env::temp_dir().join(format!(
            "ch-mcp-private-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let base = folder.clone();
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(".env"), "API_TOKEN=mcp-secret-value\n").unwrap();
        let state = AppState::open(base.join("data").join("code-hangar.db")).unwrap();
        let started = std::time::Instant::now();
        while state.startup_status().state != "ready" {
            assert_ne!(state.startup_status().state, "failed");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "startup"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let root = hangar_api::roots_add(&state, folder.to_string_lossy().into_owned()).unwrap();
        let job = hangar_api::scan_start(&state, Some(vec![root.id]), None).unwrap();
        let started = std::time::Instant::now();
        loop {
            let status = hangar_api::scan_status(&state, job.clone()).unwrap();
            if matches!(
                status.state.as_str(),
                "completed" | "failed" | "partial" | "cancelled"
            ) {
                assert_eq!(status.state, "completed");
                break;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "scan"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let project_id = hangar_api::projects_list(&state)
            .unwrap()
            .into_iter()
            .find(|project| {
                project.path.to_lowercase().trim_end_matches('\\')
                    == folder
                        .to_string_lossy()
                        .to_lowercase()
                        .trim_end_matches('\\')
            })
            .expect("the new project")
            .id;
        let env = hangar_api::project_nav_tree(&state, project_id)
            .unwrap()
            .into_iter()
            .find(|item| item.display_name == ".env")
            .and_then(|item| item.node_id)
            .expect("the .env file is listed");
        let credential = hangar_api::automation_register(
            &state,
            "private-mcp-test".to_string(),
            vec!["read_structure".to_string(), "read_body".to_string()],
            vec![project_id],
        )
        .unwrap();
        let mut server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(credential.token));
        server.outcome_wait = std::time::Duration::from_secs(30);
        // Private files are read only while Code Hangar is open.
        state.set_main_window_open(true);
        hangar_api::ai_client_surface::desktop_heartbeat(&state).unwrap();

        // The desktop: asks the person, who says yes.
        let desktop = state.clone();
        let (asked_tx, asked_rx) = std::sync::mpsc::channel();
        let desktop_worker = std::thread::spawn(move || {
            for _ in 0..200 {
                let mut asked = None;
                hangar_api::ai_requests_tick(&desktop, &mut |question| {
                    asked = Some(question.message.clone());
                    Ok(Some(true))
                })
                .unwrap();
                if let Some(message) = asked {
                    let _ = asked_tx.send(message);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });

        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "call_app_action",
                        "arguments": { "action": "file_reveal", "args": { "nodeId": env } } }
        });
        let response = parse(&server.handle_line(&call.to_string()).unwrap());
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        let question = asked_rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the desktop asked the person");
        assert!(question.contains("private-mcp-test"), "{question}");
        assert!(text.contains("mcp-secret-value"), "{text}");
        desktop_worker.join().unwrap();
        drop(server);
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Adding a folder needs no confirmation: no
    /// form is sent, even to a client that can show one, and the desktop adds the folder
    /// without asking anyone.
    #[test]
    fn adding_a_folder_sends_no_form_and_asks_nobody() {
        let base = std::env::temp_dir().join(format!(
            "ch-mcp-noform-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old.log"), "old").unwrap();
        let state = AppState::open(base.join("data").join("code-hangar.db")).unwrap();
        let started = std::time::Instant::now();
        while state.startup_status().state != "ready" {
            assert_ne!(state.startup_status().state, "failed");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "startup"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("a.txt"), "a").unwrap();
        let root = hangar_api::roots_add(&state, elsewhere.to_string_lossy().into_owned()).unwrap();
        let job = hangar_api::scan_start(&state, Some(vec![root.id]), None).unwrap();
        while !matches!(
            hangar_api::scan_status(&state, job.clone())
                .unwrap()
                .state
                .as_str(),
            "completed" | "failed" | "partial" | "cancelled"
        ) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(120),
                "scan"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let granted = hangar_api::projects_list(&state).unwrap()[0].id;
        let credential = hangar_api::automation_register(
            &state,
            "noform-test".to_string(),
            vec!["read_structure".to_string()],
            vec![granted],
        )
        .unwrap();
        let mut server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(credential.token));
        server.outcome_wait = std::time::Duration::ZERO;
        let script = [
            json!({
                "jsonrpc": "2.0", "id": "init", "method": "initialize",
                "params": { "protocolVersion": "2025-06-18",
                            "capabilities": { "elicitation": {} },
                            "clientInfo": { "name": "t", "version": "1" } }
            })
            .to_string(),
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "request_add_folder",
                            "arguments": { "path": folder.to_string_lossy() } }
            })
            .to_string(),
        ];
        let mut output = Vec::new();
        server
            .serve(io::Cursor::new(script.join("\n") + "\n"), &mut output)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(!text.contains("elicitation/create"), "{text}");
        // The desktop adds it without asking anyone.
        hangar_api::ai_requests_tick(&state, &mut |_| panic!("adding a folder asks nothing"))
            .unwrap();
        assert!(hangar_api::roots_list(&state)
            .unwrap()
            .iter()
            .any(|root| root.path.to_lowercase().ends_with("project")));
        // The scan adding the folder started is stopped and waited for: no thread
        // outlives the test still using its encrypted database.
        assert_eq!(server.shutdown(), 0);
        drop(server);
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// This server has no online AI (no network): a read that needs it is handed to
    /// Code Hangar's window, never refused as unavailable and never run here.
    #[test]
    fn an_online_ai_read_is_handed_to_the_window() {
        let base = std::env::temp_dir().join(format!(
            "ch-mcp-online-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = AppState::open(base.join("data").join("code-hangar.db")).unwrap();
        let started = std::time::Instant::now();
        while state.startup_status().state != "ready" {
            assert_ne!(state.startup_status().state, "failed");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "startup"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a").unwrap();
        let root = hangar_api::roots_add(&state, folder.to_string_lossy().into_owned()).unwrap();
        let job = hangar_api::scan_start(&state, Some(vec![root.id]), None).unwrap();
        while !matches!(
            hangar_api::scan_status(&state, job.clone())
                .unwrap()
                .state
                .as_str(),
            "completed" | "failed" | "partial" | "cancelled"
        ) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(120),
                "scan"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let granted = hangar_api::projects_list(&state).unwrap()[0].id;
        let credential = hangar_api::automation_register(
            &state,
            "online-read-test".to_string(),
            vec!["read_structure".to_string()],
            vec![granted],
        )
        .unwrap();
        let token = credential.token.clone();
        let mut server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(credential.token));
        server.outcome_wait = std::time::Duration::ZERO;
        let script = [
            json!({
                "jsonrpc": "2.0", "id": "init", "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "capabilities": {},
                            "clientInfo": { "name": "t", "version": "1" } }
            })
            .to_string(),
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "call_app_action",
                            "arguments": { "action": "ai_provider_get" } }
            })
            .to_string(),
        ];
        let mut output = Vec::new();
        server
            .serve(io::Cursor::new(script.join("\n") + "\n"), &mut output)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(!text.contains("isn't available"), "{text}");
        // Code Hangar closed: refused at once rather than left waiting.
        assert!(text.contains("Open Code Hangar first"), "{text}");
        drop(server);
        // Running near the clock (no window): handed to Code Hangar, which answers it. The
        // window isn't needed.
        hangar_api::ai_client_surface::desktop_heartbeat(&state).unwrap();
        let mut server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(token.clone()));
        server.outcome_wait = std::time::Duration::ZERO;
        let mut output = Vec::new();
        server
            .serve(io::Cursor::new(script.join("\n") + "\n"), &mut output)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(!text.contains("window first"), "{text}");
        assert!(!text.contains("Open Code Hangar first"), "{text}");
        assert!(text.contains("Code Hangar must be open"), "{text}");
        drop(server);
        // With its window open too: the same.
        state.set_main_window_open(true);
        hangar_api::ai_client_surface::desktop_heartbeat(&state).unwrap();
        let mut server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(token));
        server.outcome_wait = std::time::Duration::ZERO;
        let mut output = Vec::new();
        server
            .serve(io::Cursor::new(script.join("\n") + "\n"), &mut output)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Code Hangar must be open"), "{text}");
        drop(server);
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tools_call_with_non_object_params_is_invalid_params() {
        // A non-object params value must yield -32602 with a helpful message, not the
        // misleading "Unknown tool: " a bare name lookup would produce.
        let response = parse(
            &server()
                .handle_line(r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":[1,2,3]}"#)
                .unwrap(),
        );
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
        assert!(response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("object with a name field"));
    }

    #[test]
    fn resources_read_is_resource_not_found() {
        // The method exists (resources capability advertised) but no resource is
        // exposed: MCP -32002, not JSON-RPC -32601.
        let response = parse(
            &server()
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":13,"method":"resources/read","params":{"uri":"codehangar://nope"}}"#,
                )
                .unwrap(),
        );
        assert_eq!(response["error"]["code"], RESOURCE_NOT_FOUND);
    }

    #[test]
    fn malformed_json_is_parse_error() {
        let response = parse(&server().handle_line("{not json").unwrap());
        assert_eq!(response["error"]["code"], PARSE_ERROR);
    }

    #[test]
    fn batch_request_array_is_rejected_not_swallowed() {
        // A top-level array must fail fast with an explicit error rather than be
        // silently dropped (which would hang a batching peer).
        reset_json_wipe_audit();
        let response = parse(
            &server()
                .handle_line(
                    r#"[{"jsonrpc":"2.0","id":1,"method":"ping","params":{"marker":"synthetic-wipe-marker"}}]"#,
                )
                .unwrap(),
        );
        assert_eq!(response["error"]["code"], INVALID_REQUEST);
        assert_eq!(
            response["error"]["message"],
            "Batch requests are not supported; send one JSON-RPC message per line."
        );
        assert_json_wipes(1);
    }

    #[test]
    fn serve_reports_oversized_line_and_does_not_read_unbounded() {
        // A stream of non-newline bytes past the cap is reported as oversized and
        // ends the session — the read is bounded at MAX_LINE_BYTES + 1, never the
        // full (here, cap + 4096) input.
        let oversized = vec![b'a'; MAX_LINE_BYTES + 4096];
        let mut output = Vec::new();
        server()
            .serve(io::Cursor::new(oversized), &mut output)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("maximum message size"));
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn serve_handles_multiple_lines_and_skips_notifications() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n"
        );
        let mut output = Vec::new();
        server().serve(io::Cursor::new(input), &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        // The notification in the middle produces no response line.
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"id\":1"));
        assert!(lines[1].contains("\"id\":2"));
    }

    #[test]
    fn tool_call_with_invalid_token_is_reported_as_tool_error() {
        // The full translation pipeline reaches dispatch: a bogus token is refused
        // at authentication and surfaces as isError content, not a protocol error.
        let response = parse(
            &server()
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_comments","arguments":{"projectId":1,"nodeId":1}}}"#,
                )
                .unwrap(),
        );
        assert_eq!(response["result"]["isError"], true);
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_lowercase();
        assert!(text.contains("access key"));
    }

    #[test]
    fn response_mapping_distinguishes_success_from_refusal() {
        let ok =
            agent_response_to_tool_result(AgentResponse::success("r", json!({ "comments": [] })));
        assert_eq!(ok["isError"], false);
        assert!(ok["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("comments"));

        let err = agent_response_to_tool_result(AgentResponse::failure(
            "r",
            "Agent is not scoped to this project.",
        ));
        assert_eq!(err["isError"], true);
        assert!(err["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not scoped"));
    }

    // A real, authenticated round trip through the MCP layer: register an agent via
    // the same path the UI uses, then list comments for a node in its project. The
    // named-pipe endpoint (Windows-only) is what `automation_register` needs to mint
    // the credential, so this end-to-end check is gated to Windows like the agent
    // crate's pipe test.
    #[cfg(windows)]
    #[test]
    fn authenticated_list_comments_round_trip() {
        let state = AppState::memory().unwrap();
        let projects = hangar_api::projects_list(&state).unwrap();
        let (project_id, node_id) = projects
            .iter()
            .find_map(|project| {
                hangar_api::project_context_files(&state, project.id)
                    .ok()
                    .and_then(|files| files.first().map(|file| (project.id, file.node_id)))
            })
            .expect("a project with a context-file node");
        hangar_api::start_local_automation(&state).unwrap();
        let credential = hangar_api::automation_register(
            &state,
            "hermes-local".to_string(),
            vec!["comments_read".to_string()],
            vec![project_id],
        )
        .unwrap();

        let server = ConnectedAppServer::new(state, WipedOnDrop::new(credential.token));
        let request = format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"list_comments","arguments":{{"projectId":{project_id},"nodeId":{node_id}}}}}}}"#
        );
        let response = parse(&server.handle_line(&request).unwrap());
        assert_eq!(response["result"]["isError"], false);
        assert!(response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("comments"));
        // Out-of-scope and write-gate refusals are covered end to end by the
        // hangar-api `automation_comment_tools_*` unit test, which exercises the
        // same dispatch path this server calls into.
    }

    // The scope-aware `tools/list` over the wire with a REAL registered token: an app
    // granted only `read_structure` sees its structure reads (including the new
    // list_my_requests) but neither the graph reads nor any request_ tool.
    #[cfg(windows)]
    #[test]
    fn tools_list_over_wire_reflects_the_token_scopes() {
        let state = AppState::memory().unwrap();
        let project_id = hangar_api::projects_list(&state).unwrap()[0].id;
        hangar_api::start_local_automation(&state).unwrap();
        let credential = hangar_api::automation_register(
            &state,
            "hermes-structure".to_string(),
            vec!["read_structure".to_string()],
            vec![project_id],
        )
        .unwrap();

        let server = ConnectedAppServer::new(state, WipedOnDrop::new(credential.token));
        let response = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#)
                .unwrap(),
        );
        let names = names_of(&response["result"]["tools"]);
        assert!(names.contains(&"list_catalog".to_string()));
        assert!(names.contains(&"list_my_requests".to_string()));
        assert!(!names.contains(&"get_project_graph".to_string()));
        assert!(!names.iter().any(|n| n.starts_with("request_")));
    }

    #[cfg(windows)]
    #[test]
    fn tools_list_over_wire_tracks_live_pause_and_comment_write_policy() {
        let state = AppState::memory().unwrap();
        let project_id = hangar_api::projects_list(&state).unwrap()[0].id;
        hangar_api::start_local_automation(&state).unwrap();
        let credential = hangar_api::automation_register(
            &state,
            "hermes-live-policy".to_string(),
            vec![
                "read_structure".to_string(),
                "comments_read".to_string(),
                "comments_write".to_string(),
            ],
            vec![project_id],
        )
        .unwrap();
        let server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(credential.token));
        let list = || {
            let response = parse(
                &server
                    .handle_line(r#"{"jsonrpc":"2.0","id":8,"method":"tools/list"}"#)
                    .unwrap(),
            );
            names_of(&response["result"]["tools"])
        };

        let default_off = list();
        assert!(default_off.contains(&"list_catalog".to_string()));
        assert!(default_off.contains(&"list_comments".to_string()));
        assert!(!default_off.contains(&"add_comment".to_string()));
        assert!(!default_off.iter().any(|name| name.starts_with("request_")));

        hangar_api::set_comment_write_enabled(&state, true).unwrap();
        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        let enabled = list();
        assert!(enabled.contains(&"add_comment".to_string()));
        assert!(enabled.contains(&"edit_comment".to_string()));
        assert!(enabled.contains(&"request_comment_change".to_string()));
        assert!(!enabled.contains(&"request_key_save".to_string()));

        hangar_api::set_mcp_read_only_mode(&state, true).unwrap();
        let paused = list();
        assert!(paused.contains(&"list_catalog".to_string()));
        assert!(paused.contains(&"list_comments".to_string()));
        for unavailable in ["add_comment", "edit_comment", "request_comment_change"] {
            assert!(!paused.contains(&unavailable.to_string()), "{unavailable}");
        }
    }

    #[test]
    fn legacy_cleanup_tools_are_absent_and_raw_calls_are_always_unknown() {
        let server = server();
        let listed = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap(),
        );
        let names = names_of(&listed["result"]["tools"]);
        for name in [
            "request_backup_protected",
            "request_move_to_holding",
            "request_permanent_delete",
            "request_final_remove",
        ] {
            assert!(!names.contains(&name.to_string()), "{name}");
            let call = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": name, "arguments": {"nodeId": 123, "entryId": 123}},
            });
            let response = parse(&server.handle_line(&call.to_string()).unwrap());
            assert_eq!(response["error"]["code"], INVALID_PARAMS, "{name}");
            assert!(response["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Unknown tool"));
        }
    }

    /// This crate's tests link the local credential crate without its own cfg(test): the running
    /// test program must be recognised, so a key test here uses the fake vault and never the real
    /// Windows Credential Manager.
    #[test]
    fn key_tests_here_never_reach_windows_credential_manager() {
        use hangar_api::key_requests::key_vault;
        assert!(key_vault::uses_fake_vault());
        let exe = std::env::current_exe().unwrap();
        assert!(key_vault::is_cargo_test_binary(&exe), "{}", exe.display());
    }

    /// `request_key_save` was retired: an app can no longer hand Code Hangar a
    /// key. Even with every switch on, tools/list never offers it, and a raw call by name is an
    /// unknown tool that queues nothing, saves nothing and never repeats the key.
    #[cfg(windows)]
    #[test]
    fn request_key_save_is_not_offered_and_a_raw_call_is_an_unknown_tool() {
        const KEY: &str = "synthetic-typesafe-key-over-the-wire-0051";
        hangar_api::key_requests::key_vault::fake_vault_reset();
        let state = AppState::memory().unwrap();
        let project_id = hangar_api::projects_list(&state).unwrap()[0].id;
        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        hangar_api::set_comment_write_enabled(&state, true).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let credential = hangar_api::automation_register(
            &state,
            "key-app".to_string(),
            vec![
                "read_structure".to_string(),
                "comments_read".to_string(),
                "comments_write".to_string(),
            ],
            vec![project_id],
        )
        .unwrap();
        let server = ConnectedAppServer::new(state.clone(), WipedOnDrop::new(credential.token));
        let listed = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap(),
        );
        let names = names_of(&listed["result"]["tools"]);
        assert!(names.contains(&"request_comment_change".to_string()));
        assert!(!names.contains(&"request_key_save".to_string()));
        assert!(!names_of(&tool_definitions()).contains(&"request_key_save".to_string()));
        assert_eq!(method_for_tool("request_key_save"), None);

        let line = format!(
            r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"request_key_save","arguments":{{"entry":"jev_typesafe","key":"{KEY}"}}}}}}"#
        );
        let mut output = Vec::new();
        server
            .serve(format!("{line}\n").as_bytes(), &mut output)
            .unwrap();
        let said = String::from_utf8(output).unwrap();
        assert!(!said.contains(KEY), "{said}");
        let response = parse(said.trim());
        assert_eq!(response["error"]["code"], INVALID_PARAMS, "{said}");
        assert!(
            response["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Unknown tool"),
            "{said}"
        );
        assert!(hangar_api::agent_requests_pending(&state)
            .unwrap()
            .is_empty());
        assert_eq!(
            hangar_api::key_requests::key_vault::fake::read("jev-decision-api-key"),
            None
        );
        assert_eq!(server.shutdown(), 0);
    }

    // list_my_requests over the wire returns ONLY the calling app's own requests, and
    // only the safe loop-status fields. Under total control the app files a request,
    // then reads it back and sees its id/method/status.
    #[cfg(windows)]
    #[test]
    fn list_my_requests_returns_own_requests_only() {
        let state = AppState::memory().unwrap();
        let projects = hangar_api::projects_list(&state).unwrap();
        let (project_id, node_id) = projects
            .iter()
            .find_map(|project| {
                hangar_api::project_context_files(&state, project.id)
                    .ok()
                    .and_then(|files| files.first().map(|file| (project.id, file.node_id)))
            })
            .expect("a project with a context-file node");
        let human_comment =
            hangar_api::comment_add(&state, node_id, "human fixture".to_string(), None, None)
                .unwrap();

        hangar_api::set_mcp_full_control_enabled(&state, true).unwrap();
        hangar_api::start_local_automation(&state).unwrap();
        let credential = hangar_api::automation_register(
            &state,
            "hermes-req".to_string(),
            vec!["read_structure".to_string(), "comments_write".to_string()],
            vec![project_id],
        )
        .unwrap();
        let server = ConnectedAppServer::new(state, WipedOnDrop::new(credential.token));

        // Empty to start.
        let empty = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_my_requests","arguments":{}}}"#)
                .unwrap(),
        );
        assert_eq!(empty["result"]["isError"], false);
        let text = empty["result"]["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        assert_eq!(body["requests"].as_array().unwrap().len(), 0);

        // File a non-cleanup queue-only comment request, then read it back.
        let file_req = format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"request_comment_change","arguments":{{"commentId":{},"action":"edit","body":"proposed edit"}}}}}}"#,
            human_comment.id
        );
        let filed = parse(&server.handle_line(&file_req).unwrap());
        assert_eq!(filed["result"]["isError"], false);

        let listed = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_my_requests","arguments":{}}}"#)
                .unwrap(),
        );
        let text = listed["result"]["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        let requests = body["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["method"], "comment_edit");
        assert_eq!(requests[0]["status"], "pending");
        assert!(requests[0]["id"].is_number());
        // Only the safe loop-status fields are exposed — no payload/target leakage.
        assert!(requests[0].get("payloadJson").is_none());
        assert!(requests[0].get("targetId").is_none());
    }
}
