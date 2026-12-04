use hangar_core::{
    display_path_for_path, DiscoverySignal, DiscoverySourceHit, ProjectDiscoveryCandidate,
    ProjectDiscoveryReport, SessionDiscoveryCandidate,
};
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::env;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Deref;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

const KNOWN_ROOT_DEPTH: usize = 6;
const KNOWN_ROOT_MAX_DIRS: usize = 25_000;
const DEEP_ROOT_DEPTH: usize = usize::MAX;
const DEEP_ROOT_MAX_DIRS: usize = 500_000;
const CLOUD_DEEP_ROOT_DEPTH: usize = 8;
const CLOUD_DEEP_ROOT_MAX_DIRS: usize = 10_000;
const CLOUD_DEEP_ROOT_BUDGET: Duration = Duration::from_secs(10);
const SOURCE_SCAN_DEPTH: usize = 6;
const SOURCE_SCAN_MAX_FILES: usize = 1_500;
const SOURCE_SCAN_BUDGET: Duration = Duration::from_secs(12);
const SOURCE_FILE_BYTES: usize = 64 * 1024;
const SOURCE_FILE_TAIL_BYTES: usize = 64 * 1024;
const SOURCE_FILE_MAX_EXTRACTED_PATHS: usize = 40;
const SOURCE_FILE_MAX_PATH_ATTEMPTS: usize = 32;
/// The deepest a folder mentioned in text is looked for (see `existing_directory_candidate`).
const MENTIONED_PATH_MAX_LEVELS: usize = 32;
const SOURCE_TEXT_METADATA_MAX_BYTES: u64 = 16 * 1024 * 1024;
// Hard cap for the line-aware cwd probe on rollout/transcript files. Most files
// record `cwd` in the first line, but a Claude transcript can front-load a flood
// of cwd-less `queue-operation` records before the first `cwd` (~107 KB seen on
// the real machine), so the probe keeps reading whole lines up to this bound
// before giving up. Read in ~64 KB chunks so an oversized transcript never pulls
// its whole body into memory just to find one cwd.
const SESSION_CWD_PROBE_MAX_BYTES: u64 = 1024 * 1024;
const SESSION_CWD_PROBE_CHUNK_BYTES: usize = 64 * 1024;
const SESSION_TITLE_PROBE_BYTES: usize = 256 * 1024;
const SESSION_TITLE_MAX_CHARS: usize = 80;
// App project registries (e.g. ~/.claude.json) hold the deliberate-projects list
// but can grow large with history, so they get a generous cap of their own —
// missing the registry would mean missing every project from that app.
const REGISTRY_MAX_BYTES: u64 = 256 * 1024 * 1024;
// Project/app attribution runs on the project-list hot path. OpenCode is queried
// only through bounded metadata rows, while Oh My Pi is walked with explicit
// directory, entry, file, depth, time and per-file byte ceilings.
const OPENCODE_ATTRIBUTION_ROW_LIMIT: usize = 10_000;
const OMP_ATTRIBUTION_MAX_DEPTH: usize = 6;
const OMP_ATTRIBUTION_MAX_DIRS: usize = 512;
const OMP_ATTRIBUTION_MAX_ENTRIES: usize = 5_000;
const OMP_ATTRIBUTION_MAX_FILES: usize = 1_500;
const OMP_ATTRIBUTION_BUDGET: Duration = Duration::from_secs(2);
const SQLITE_TEXT_ROWS_PER_COLUMN: usize = 200;
const SQLITE_METADATA_MAX_BYTES: u64 = 64 * 1024 * 1024;
const ESTIMATE_DEPTH: usize = 2;
const ESTIMATE_MAX_ITEMS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredRoot {
    pub project_id: Option<i64>,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryOptions {
    /// Maximum number of project candidates returned. Zero keeps every result
    /// produced by the already-bounded discovery pass.
    pub limit: usize,
    /// Maximum number of sessions returned, independently of the project limit.
    /// A shared cap used to hide whole providers once the project list reached
    /// its limit (for example OpenCode and Oh My Pi after 500 earlier rows).
    /// Zero keeps the complete, already-bounded local session inventory.
    pub session_limit: usize,
    /// Include project-less conversations (loose sessions: Codex date-slug
    /// scratch runs, transcripts with no resolvable cwd). On by default so
    /// "sessions soltas" surface out of the box; the UI toggles still hide them.
    pub include_loose_sessions: bool,
    /// Include autonomous agent sessions (Hermes/NemoClaw/OpenClaw chat agents).
    /// Off by default.
    pub include_agents: bool,
    /// Enumerate explicit local skill stores and retain their technical
    /// candidates. Off by default because large WSL skill trees are expensive
    /// and the normal project list hides them anyway.
    pub include_technical_candidates: bool,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            limit: 100,
            session_limit: 100,
            include_loose_sessions: true,
            include_agents: false,
            include_technical_candidates: false,
        }
    }
}

/// Whether a session source belongs to an autonomous agent framework (Hermes,
/// NemoClaw, OpenClaw) rather than an editor/CLI coding session. Agent sessions
/// are gated behind the "include agents" option.
fn is_agent_session_kind(source_kind: &str) -> bool {
    source_kind.contains("hermes")
        || source_kind.contains("nemoclaw")
        || source_kind.contains("openclaw")
}

/// Drop sessions the caller did not opt into: agent sessions unless
/// `include_agents`, and project-less (loose) sessions unless
/// `include_loose_sessions`. Sessions tied to a project are always kept.
fn filter_sessions_by_options(
    sessions: &mut Vec<SessionDiscoveryCandidate>,
    options: &DiscoveryOptions,
) {
    sessions.retain(|session| {
        if is_agent_session_kind(&session.source_kind) {
            return options.include_agents;
        }
        if session.association == "loose_session" {
            return options.include_loose_sessions;
        }
        true
    });
}

fn truncate_to_limit<T>(values: &mut Vec<T>, limit: usize) {
    if limit > 0 && values.len() > limit {
        values.truncate(limit);
    }
}

/// Directories and metadata files Code Hangar treats as local session/transcript
/// stores. Used to bound which paths the read-only session preview may open, so
/// it can never be turned into an arbitrary local file reader.
pub fn session_store_roots() -> Vec<PathBuf> {
    let sources = discovery_sources();
    let mut roots = sources
        .iter()
        .filter(|source| {
            matches!(
                source.mode,
                SourceMode::TextMetadata
                    | SourceMode::SqliteMetadata
                    | SourceMode::OpenCodeState
                    | SourceMode::CursorProjectTranscripts
                    | SourceMode::CursorIdeChats
                    | SourceMode::HermesState
                    | SourceMode::OpenClawState
            )
        })
        .map(|source| source.path.clone())
        .collect::<Vec<_>>();
    for source in sources
        .iter()
        .filter(|source| source.mode == SourceMode::OpenClawState)
    {
        roots.extend(openclaw_agent_database_paths(&source.path));
    }
    roots
}

#[derive(Debug, Clone)]
struct DiscoverySource {
    kind: String,
    label: String,
    path: PathBuf,
    detail: Option<String>,
    mode: SourceMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceMode {
    KnownFolder,
    TextMetadata,
    SqliteMetadata,
    /// OpenCode's current SQLite store is routinely larger than the generic
    /// metadata cap. Read only its project/session tables with schema-aware,
    /// bounded queries; never scan message bodies during discovery.
    OpenCodeState,
    CursorProjectTranscripts,
    /// Cursor's in-IDE (Composer/agent) conversations, read from the small metadata
    /// keys of its global `state.vscdb`. A dedicated mode (not `SqliteMetadata`)
    /// because that DB is ~344 MB on a real machine — far past `SQLITE_METADATA_MAX_BYTES`
    /// — so the generic reader skips it and these chats are otherwise never surfaced.
    /// This reader touches only a handful of tiny `ItemTable` rows, never the ~41k
    /// content blobs, so it is safe regardless of the file's size.
    CursorIdeChats,
    HermesState,
    OpenClawState,
}

#[derive(Debug, Default)]
struct CandidateBuilder {
    path: PathBuf,
    source_kinds: BTreeSet<String>,
    signals: Vec<DiscoverySignal>,
    score: u64,
    // Per-report snapshot, discarded with this builder. Many sessions share a cwd.
    markers_checked: bool,
}

#[derive(Debug, Clone, Copy)]
struct FolderScanLimits {
    max_depth: usize,
    max_dirs: usize,
    max_duration: Option<Duration>,
}

#[derive(Debug, Default)]
struct SessionBuilder {
    path: PathBuf,
    display_name: Option<String>,
    source_kind: String,
    source_label: String,
    session_kind: String,
    linked_project_paths: BTreeSet<PathBuf>,
    confidence: String,
    modified_ms: Option<i64>,
    /// For a Claude desktop app session file: the Claude Code session it runs
    /// (`cliSessionId`). That session's transcript is the same conversation, so
    /// `finalize_sessions` folds the two rows into one.
    wrapped_claude_session_id: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct ProjectMarker {
    file_name: &'static str,
    kind: &'static str,
    label: &'static str,
    score: u64,
}

const PROJECT_MARKERS: &[ProjectMarker] = &[
    ProjectMarker {
        file_name: "README.md",
        kind: "readme",
        label: "README project context",
        score: 16,
    },
    ProjectMarker {
        file_name: "AGENTS.md",
        kind: "agent_context",
        label: "AGENTS.md agent context",
        score: 24,
    },
    ProjectMarker {
        file_name: "CLAUDE.md",
        kind: "claude_context",
        label: "Claude project context",
        score: 24,
    },
    ProjectMarker {
        file_name: "GEMINI.md",
        kind: "gemini_context",
        label: "Gemini/Antigravity context",
        score: 22,
    },
    ProjectMarker {
        file_name: "package.json",
        kind: "node_project",
        label: "Node project manifest",
        score: 18,
    },
    ProjectMarker {
        file_name: "pyproject.toml",
        kind: "python_project",
        label: "Python project manifest",
        score: 18,
    },
    ProjectMarker {
        file_name: "Cargo.toml",
        kind: "rust_project",
        label: "Rust project manifest",
        score: 18,
    },
    ProjectMarker {
        file_name: "go.mod",
        kind: "go_project",
        label: "Go project manifest",
        score: 18,
    },
    ProjectMarker {
        file_name: ".cursorrules",
        kind: "cursor_rules",
        label: "Cursor rules",
        score: 20,
    },
    ProjectMarker {
        file_name: ".clinerules",
        kind: "cline_rules",
        label: "Cline rules",
        score: 18,
    },
    ProjectMarker {
        file_name: ".github/copilot-instructions.md",
        kind: "copilot_instructions",
        label: "GitHub Copilot project instructions",
        score: 18,
    },
    ProjectMarker {
        file_name: ".windsurfrules",
        kind: "windsurf_rules",
        label: "Windsurf legacy rules",
        score: 18,
    },
    ProjectMarker {
        file_name: ".aider.chat.history.md",
        kind: "aider_history",
        label: "Aider local chat history",
        score: 20,
    },
    ProjectMarker {
        file_name: ".aider.input.history",
        kind: "aider_input_history",
        label: "Aider local input history",
        score: 14,
    },
    ProjectMarker {
        file_name: ".aider.conf.yml",
        kind: "aider_config",
        label: "Aider project configuration",
        score: 16,
    },
    ProjectMarker {
        file_name: ".aider.conf.yaml",
        kind: "aider_config",
        label: "Aider project configuration",
        score: 10,
    },
    ProjectMarker {
        file_name: "docker-compose.yml",
        kind: "compose_project",
        label: "Docker Compose project",
        score: 14,
    },
    ProjectMarker {
        file_name: "requirements.txt",
        kind: "python_requirements",
        label: "Python requirements",
        score: 10,
    },
    ProjectMarker {
        file_name: "SKILL.md",
        kind: "skill_definition",
        label: "Local agent skill",
        score: 20,
    },
    ProjectMarker {
        file_name: "openclaw.json",
        kind: "openclaw_config",
        label: "OpenClaw local configuration",
        score: 22,
    },
    ProjectMarker {
        file_name: "MEMORY.md",
        kind: "agent_memory",
        label: "Local agent memory",
        score: 14,
    },
    ProjectMarker {
        file_name: "SOUL.md",
        kind: "agent_persona",
        label: "Local agent persona",
        score: 14,
    },
];

pub fn discover_known_projects(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
) -> ProjectDiscoveryReport {
    discover_known_projects_scoped(registered_roots, options, false)
}

/// Restore app/session metadata without recursively searching general folders.
/// Explicit discovery retains that wider traversal through `discover_known_projects`.
pub fn discover_session_inventory(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
) -> ProjectDiscoveryReport {
    discover_known_projects_scoped(registered_roots, options, true)
}

fn scan_inventory_sources(
    sources: Vec<DiscoverySource>,
    options: &DiscoveryOptions,
    session_inventory_only: bool,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Vec<DiscoverySourceHit> {
    let mut searched_locations = Vec::new();
    for source in sources {
        // Stopped: the rest is not read. The caller drops the whole report.
        if discovery_cancelled() {
            break;
        }
        let exists = discovery_metadata_entry_exists(&source.path);
        let broad_cloud_source =
            exists && source.mode == SourceMode::KnownFolder && is_cloud_backed_path(&source.path);
        let skipped_folder = session_inventory_only && source.mode == SourceMode::KnownFolder;
        searched_locations.push(DiscoverySourceHit {
            scan_limited: false,
            conversations_may_be_missing: false,
            ran_out_of_time: false,
            source_kind: source.kind.to_string(),
            source_label: source.label.to_string(),
            path: display_path(&source.path),
            exists,
            detail: if skipped_folder {
                Some("Skipped: while finding AI conversations, Code Hangar doesn't search whole folders. To search this one, use Find all my projects or Search a folder or drive.".to_string())
            } else if broad_cloud_source {
                Some("Skipped: this big folder is synced by a cloud service, so Code Hangar doesn't search all of it. Projects you added and folders your AI apps point to inside it still count. To search it, use Search a folder or drive.".to_string())
            } else {
                source.detail.clone()
            },
        });
        if !exists
            || broad_cloud_source
            || skipped_folder
            || (is_explicit_skill_source(&source) && !options.include_technical_candidates)
        {
            continue;
        }
        let cut_off = scan_discovery_source(&source, candidates, sessions);
        record_cut_off(
            searched_locations.last_mut().unwrap(),
            &source,
            cut_off,
            options,
        );
    }
    searched_locations
}

/// Why one source was not read to the end. Every cut-off is reported: the source
/// is marked `scan_limited` and its `detail` says in plain words what may be missing,
/// so a list cut short never looks complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CutOff {
    /// The source's time budget ran out (otherwise it held more files, folders or
    /// rows than one scan reads).
    time: bool,
    /// Something that could be a conversation was left unread. False when only other
    /// files were, such as the sub-agent transcripts inside a Claude conversation's
    /// folder: every conversation is listed, but a folder only they name may not be.
    conversations: bool,
}

impl CutOff {
    fn time(conversations: bool) -> Self {
        Self {
            time: true,
            conversations,
        }
    }

    fn size(conversations: bool) -> Self {
        Self {
            time: false,
            conversations,
        }
    }
}

/// Whether a source can hold conversations that are listed (see
/// `should_list_session_file`), as opposed to one that only points to folders.
/// A Hermes or OpenClaw home folder can: the `sessions.json` index in it is listed,
/// whatever the kind of the store that reaches it (`file_may_list_conversations`).
fn source_can_list_conversations(source: &DiscoverySource) -> bool {
    match source.mode {
        SourceMode::TextMetadata => {
            (is_listable_session_source_kind(&source.kind)
                && !matches!(
                    source.kind.as_str(),
                    "gemini_antigravity_brain"
                        | "gemini_antigravity_ide_brain"
                        | "claude_code_sessions"
                ))
                || source.kind.contains("hermes")
                || source.kind.contains("openclaw")
        }
        SourceMode::CursorProjectTranscripts
        | SourceMode::CursorIdeChats
        | SourceMode::OpenCodeState
        | SourceMode::HermesState
        | SourceMode::OpenClawState => true,
        SourceMode::KnownFolder | SourceMode::SqliteMetadata => false,
    }
}

/// Whether a file of a store could add a listed conversation when read: one of the
/// store's own conversation files, or a Hermes or OpenClaw `sessions.json` index,
/// which `scan_metadata_file` lists from a store of any Hermes or OpenClaw kind.
fn file_may_list_conversations(file: &Path, kind: &str) -> bool {
    should_list_session_file(file, kind)
        || is_hermes_sessions_file(file, kind)
        || is_openclaw_sessions_file(file, kind)
}

/// Marks a source that was not read to the end. It counts against the conversation
/// list only when a conversation it may have left unread would be listed: agent
/// chats (Hermes, NemoClaw, OpenClaw) are left out unless the report includes
/// them, so a store of them cut short hides nothing from a list without them.
fn record_cut_off(
    hit: &mut DiscoverySourceHit,
    source: &DiscoverySource,
    cut_off: Option<CutOff>,
    options: &DiscoveryOptions,
) {
    let Some(cut_off) = cut_off else {
        return;
    };
    let listed = options.include_agents || !is_agent_session_kind(&source.kind);
    hit.scan_limited = true;
    hit.conversations_may_be_missing = cut_off.conversations && listed;
    hit.ran_out_of_time = cut_off.time;
    hit.detail = Some(cut_off_detail(source, cut_off, listed));
}

/// The plain-words reason a source's results may be incomplete. `listed` says
/// whether the report lists this source's conversations.
fn cut_off_detail(source: &DiscoverySource, cut_off: CutOff, listed: bool) -> String {
    let folder = matches!(source.mode, SourceMode::KnownFolder);
    if cut_off.conversations && !listed {
        // What may be unread is agent chats, which this report leaves out: only the
        // project folders they point to can be missing from it.
        return if cut_off.time {
            "Code Hangar ran out of time reading this, so some project folders its conversations point to may be missing. Try again when your PC is less busy. Its conversations are agent chats, which aren't listed unless you include them.".to_string()
        } else {
            "This holds more than Code Hangar reads in one go, so some project folders its conversations point to may be missing. Its conversations are agent chats, which aren't listed unless you include them.".to_string()
        };
    }
    let missing = if cut_off.conversations {
        "some of its conversations may be missing from the list"
    } else if folder {
        "some projects in it may be missing"
    } else if source_can_list_conversations(source) {
        return if cut_off.time {
            "Every conversation here was read, but Code Hangar ran out of time for the other files, so some project folders they point to may be missing. Try again when your PC is less busy.".to_string()
        } else {
            "Every conversation here was read, but not every other file (there are more than Code Hangar reads in one go), so some project folders they point to may be missing.".to_string()
        };
    } else {
        "some project folders it points to may be missing"
    };
    if cut_off.time {
        format!("Code Hangar ran out of time reading this, so {missing}. Try again when your PC is less busy.")
    } else {
        format!("This holds more than Code Hangar reads in one go, so {missing}.")
    }
}

fn discover_known_projects_scoped(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
    session_inventory_only: bool,
) -> ProjectDiscoveryReport {
    // A run without a Stop: the token is never cancelled, so a report always comes back.
    discover_known_projects_with(
        registered_roots,
        options,
        session_inventory_only,
        discovery_sources,
        add_all_registry_projects,
        &DiscoveryCancel::new(),
    )
    .unwrap_or_else(|| empty_discovery_report(Instant::now()))
}

fn empty_discovery_report(started: Instant) -> ProjectDiscoveryReport {
    ProjectDiscoveryReport {
        candidates: Vec::new(),
        sessions: Vec::new(),
        searched_locations: Vec::new(),
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        total_candidates: 0,
        total_sessions: 0,
    }
}

fn discover_known_projects_with(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
    session_inventory_only: bool,
    sources: impl FnOnce() -> Vec<DiscoverySource>,
    registry_projects: impl FnOnce(&mut BTreeMap<String, CandidateBuilder>),
    cancel: &DiscoveryCancel,
) -> Option<ProjectDiscoveryReport> {
    let started = Instant::now();
    let _cancel_scope = DiscoveryCancelGuard::enter(cancel);
    if discovery_cancelled() {
        return None;
    }
    let _folder_memo = ScanFolderMemo::enter();
    let mut candidates: BTreeMap<String, CandidateBuilder> = BTreeMap::new();
    let mut sessions: BTreeMap<String, SessionBuilder> = BTreeMap::new();
    let searched_locations = scan_inventory_sources(
        sources(),
        &options,
        session_inventory_only,
        &mut candidates,
        &mut sessions,
    );
    if discovery_cancelled() {
        return None;
    }

    // Registry-based projects: the deliberate projects from each app's own
    // registry (Windows and every WSL distro), not folder-marker guesses.
    registry_projects(&mut candidates);
    if discovery_cancelled() {
        return None;
    }

    mark_registered_state(&mut candidates, registered_roots);
    // Projects come from registries and real sessions, never folder heuristics
    // alone — this is what stops random folders showing up as projects.
    candidates.retain(|_, builder| {
        candidate_is_visible_global_discovery_item(builder, options.include_technical_candidates)
    });
    let total_candidates = candidates.len() as u64;
    let mut candidates = candidates
        .into_values()
        .map(finalize_candidate)
        .collect::<Vec<_>>();
    candidates.sort_by(|a, b| {
        b.score.cmp(&a.score).then_with(|| {
            a.path
                .to_ascii_lowercase()
                .cmp(&b.path.to_ascii_lowercase())
        })
    });
    truncate_to_limit(&mut candidates, options.limit);
    if discovery_cancelled() {
        return None;
    }
    add_candidate_estimates(&mut candidates);
    if discovery_cancelled() {
        return None;
    }
    let mut sessions = finalize_sessions(sessions, registered_roots);
    filter_sessions_by_options(&mut sessions, &options);
    let total_sessions = sessions.len() as u64;
    truncate_to_limit(&mut sessions, options.session_limit);
    if discovery_cancelled() {
        return None;
    }

    Some(ProjectDiscoveryReport {
        candidates,
        sessions,
        searched_locations,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        total_candidates,
        total_sessions,
    })
}

pub fn discover_projects_in_root(
    root: &Path,
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
) -> ProjectDiscoveryReport {
    discover_projects_in_root_with_source_provider(
        root,
        registered_roots,
        options,
        discovery_sources,
    )
}

// Keep production source collection at the same points in the scan, while
// letting fixture tests supply only sources they own instead of host stores.
fn discover_projects_in_root_with_source_provider(
    root: &Path,
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
    mut source_provider: impl FnMut() -> Vec<DiscoverySource>,
) -> ProjectDiscoveryReport {
    let started = Instant::now();
    let _folder_memo = ScanFolderMemo::enter();
    let source = DiscoverySource {
        kind: "deep_scan_root".to_string(),
        label: "Folder you searched".to_string(),
        path: root.to_path_buf(),
        detail: Some(
            "Searches inside the folder you picked for signs of a project. It only looks, and changes nothing.".to_string(),
        ),
        mode: SourceMode::KnownFolder,
    };
    let exists = discovery_metadata_directory_exists(&source.path);
    let mut searched_locations = vec![DiscoverySourceHit {
        scan_limited: false,
        conversations_may_be_missing: false,
        ran_out_of_time: false,
        source_kind: source.kind.clone(),
        source_label: source.label.clone(),
        path: display_path(&source.path),
        exists,
        detail: source.detail.clone(),
    }];
    let mut candidates: BTreeMap<String, CandidateBuilder> = BTreeMap::new();
    let mut sessions: BTreeMap<String, SessionBuilder> = BTreeMap::new();
    if exists {
        // Everything outside `root` is pruned below, so don't build it at all.
        let _scope = DiscoveryScopeGuard::enter(root);
        let _step = DiscoveryStepGuard;
        set_discovery_step(Some("Looking inside the folder you picked".to_string()));
        let limits = if is_cloud_backed_path(root) {
            FolderScanLimits {
                max_depth: CLOUD_DEEP_ROOT_DEPTH,
                max_dirs: CLOUD_DEEP_ROOT_MAX_DIRS,
                max_duration: Some(CLOUD_DEEP_ROOT_BUDGET),
            }
        } else {
            FolderScanLimits {
                max_depth: DEEP_ROOT_DEPTH,
                max_dirs: DEEP_ROOT_MAX_DIRS,
                max_duration: None,
            }
        };
        let cut_off = scan_folder_source(
            &source,
            &mut candidates,
            limits,
            "deep_folder_marker",
            4,
            true,
        );
        record_cut_off(&mut searched_locations[0], &source, cut_off, &options);
        for known_source in source_provider() {
            if !discovery_metadata_entry_exists(&known_source.path) {
                continue;
            }
            if !same_path(&known_source.path, root) && !is_child_of(&known_source.path, root) {
                continue;
            }
            searched_locations.push(DiscoverySourceHit {
                scan_limited: false,
                conversations_may_be_missing: false,
                ran_out_of_time: false,
                source_kind: known_source.kind.to_string(),
                source_label: known_source.label.to_string(),
                path: display_path(&known_source.path),
                exists: true,
                detail: known_source.detail.clone(),
            });
            let cut_off = scan_discovery_source(&known_source, &mut candidates, &mut sessions);
            record_cut_off(
                searched_locations.last_mut().unwrap(),
                &known_source,
                cut_off,
                &options,
            );
        }

        // A folder found under the root only counts as a *strong*, auto-addable
        // match when a local AI session has actually worked inside it. Those
        // transcripts live outside the scanned tree (~/.claude, ~/.codex, Cursor's
        // workspace storage, …), so the in-root loop above never sees them and a
        // deep scan of a plain code directory would link zero sessions. Sweep
        // every session-carrying source globally and keep only the links that
        // point back inside the root.
        cross_reference_global_sessions(
            root,
            &source_provider(),
            &mut candidates,
            &mut sessions,
            &mut searched_locations,
            &options,
        );
    }
    mark_registered_state(&mut candidates, registered_roots);
    let total_candidates = candidates.len() as u64;
    let mut candidates = candidates
        .into_values()
        .map(finalize_candidate)
        .collect::<Vec<_>>();
    candidates.sort_by(|a, b| {
        b.score.cmp(&a.score).then_with(|| {
            a.path
                .to_ascii_lowercase()
                .cmp(&b.path.to_ascii_lowercase())
        })
    });
    truncate_to_limit(&mut candidates, options.limit);
    add_candidate_estimates(&mut candidates);
    let mut sessions = finalize_sessions(sessions, registered_roots);
    filter_sessions_by_options(&mut sessions, &options);
    let total_sessions = sessions.len() as u64;
    truncate_to_limit(&mut sessions, options.session_limit);

    ProjectDiscoveryReport {
        candidates,
        sessions,
        searched_locations,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        total_candidates,
        total_sessions,
    }
}

fn discovery_sources() -> Vec<DiscoverySource> {
    let mut sources = Vec::new();
    // Only the places AI apps keep: a folder no AI app recorded is not an AI project
    // for Code Hangar (JC, 20 Nov 2026), so general folders such as Documents,
    // Downloads, `C:\ExampleWork` or `D:\Projects` are no longer walked. "Search a folder or
    // drive" still looks inside any folder the person picks.
    if let Some(home) = home_dir() {
        push_known_folder(
            &mut sources,
            "claude_chat_projects",
            "Claude Chat projects",
            home.join("Documents").join("Claude").join("Projects"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_known_folder(
            &mut sources,
            "windsurf_documents",
            "Windsurf document projects",
            home.join("Documents").join("Windsurf"),
        );
        let codex_home = env_path("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        push_source(
            &mut sources,
            "codex_sessions",
            "ChatGPT conversations",
            codex_home.join("sessions"),
            SourceMode::TextMetadata,
            "Looks in ChatGPT / Codex conversations for the folders you worked in.",
        );
        push_source(
            &mut sources,
            "codex_archived_sessions",
            "ChatGPT archived conversations",
            codex_home.join("archived_sessions"),
            SourceMode::TextMetadata,
            "Looks in archived ChatGPT (Codex) conversations too, so older ones still show up.",
        );
        push_known_folder(
            &mut sources,
            "codex_skills",
            "ChatGPT user skills",
            codex_home.join("skills"),
        );
        push_source(
            &mut sources,
            "codex_index",
            "ChatGPT conversation list",
            codex_home.join("session_index.jsonl"),
            SourceMode::TextMetadata,
            "Reads ChatGPT's (Codex) list of conversations to find project folders.",
        );
        push_source(
            &mut sources,
            "codex_state",
            "ChatGPT thread state",
            codex_home.join("state_5.sqlite"),
            SourceMode::SqliteMetadata,
            "Reads ChatGPT's (Codex) saved conversation details, such as the folder each one worked in.",
        );

        push_source(
            &mut sources,
            "opencode_state",
            "OpenCode projects and conversations",
            opencode_state_db_for_home(&home),
            SourceMode::OpenCodeState,
            "Reads OpenCode's list of projects and conversations without changing it. Messages are opened only when you open that conversation.",
        );

        push_source(
            &mut sources,
            "omp_sessions",
            "Oh My Pi conversations",
            omp_sessions_dir_for_home(&home),
            SourceMode::TextMetadata,
            "Reads the start of each Oh My Pi conversation to find the folder it worked in.",
        );

        let claude_home = env_path("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
        push_source(
            &mut sources,
            "claude_code_projects",
            "Claude Code projects",
            claude_home.join("projects"),
            SourceMode::TextMetadata,
            "Looks in Claude Code conversations for the folders you worked in.",
        );
        push_source(
            &mut sources,
            "claude_code_sessions",
            "Claude Code conversations",
            claude_home.join("sessions"),
            SourceMode::TextMetadata,
            "Reads Claude Code's saved conversation details.",
        );
        push_source(
            &mut sources,
            "claude_file_history",
            "Claude Code file history",
            claude_home.join("file-history"),
            SourceMode::TextMetadata,
            "Reads Claude Code's file history to see which files and folders its conversations touched.",
        );
        push_known_folder(
            &mut sources,
            "claude_skills",
            "Claude user skills",
            claude_home.join("skills"),
        );
        push_source(
            &mut sources,
            "claude_commands",
            "Claude user commands",
            claude_home.join("commands"),
            SourceMode::TextMetadata,
            "Reads your Claude commands for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "claude_subagents",
            "Claude user subagents",
            claude_home.join("agents"),
            SourceMode::TextMetadata,
            "Reads your Claude subagents for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "gemini_antigravity_brain",
            "Antigravity brain",
            home.join(".gemini").join("antigravity").join("brain"),
            SourceMode::TextMetadata,
            "Reads Antigravity's task notes to find project folders.",
        );
        push_source(
            &mut sources,
            "gemini_antigravity_conversations",
            "Antigravity conversations",
            home.join(".gemini")
                .join("antigravity")
                .join("conversations"),
            SourceMode::TextMetadata,
            "Reads Antigravity's conversation details to find project folders.",
        );
        // Antigravity IDE keeps a SECOND, independent store under `antigravity-ide/`
        // whose conversations exist only there. Register its `conversations` + `brain`
        // trees and its own summaries proto (for project links). Overlapping
        // conversations are deduped by UUID against the main store above so they are
        // not listed twice — see `main_antigravity_conversation_uuids`. The
        // `antigravity-backup/` mirror is deliberately NOT registered (identical copy).
        push_source(
            &mut sources,
            "gemini_antigravity_ide_conversations",
            "Antigravity IDE conversations",
            home.join(".gemini")
                .join("antigravity-ide")
                .join("conversations"),
            SourceMode::TextMetadata,
            "Reads Antigravity's second conversation store, skipping conversations already found in the main one.",
        );
        push_source(
            &mut sources,
            "gemini_antigravity_ide_brain",
            "Antigravity IDE brain",
            home.join(".gemini").join("antigravity-ide").join("brain"),
            SourceMode::TextMetadata,
            "Reads Antigravity's second set of task notes to find project folders.",
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_source(
            &mut sources,
            "gemini_cli_tmp",
            "Gemini CLI checkpoints",
            home.join(".gemini").join("tmp"),
            SourceMode::TextMetadata,
            "Reads Gemini CLI checkpoints to find project folders.",
        );
        push_known_folder(
            &mut sources,
            "gemini_skills",
            "Gemini/Antigravity user skills",
            home.join(".gemini").join("skills"),
        );
        // The two newest skill roots. `.agents/skills` is the cross-tool location
        // several agents now read, and Copilot keeps its own. Counted on one real
        // machine: 27 and 9 skill folders that no source reached, so they existed
        // on disk and appeared nowhere in the app. Added conditionally, so a tool
        // that is not installed is not offered.
        push_known_folder_if_dir(
            &mut sources,
            "shared_agent_skills",
            "Shared agent skills",
            home.join(".agents").join("skills"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_known_folder_if_dir(
            &mut sources,
            "copilot_skills",
            "GitHub Copilot user skills",
            home.join(".copilot").join("skills"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_source(
            &mut sources,
            "openclaw_home",
            "OpenClaw local state",
            home.join(".openclaw"),
            SourceMode::TextMetadata,
            "Reads OpenClaw's saved state to find its workspace and project folders.",
        );
        push_source(
            &mut sources,
            "openclaw_state_sessions",
            "OpenClaw conversation database",
            home.join(".openclaw").join("state").join("openclaw.sqlite"),
            SourceMode::OpenClawState,
            "Reads OpenClaw's list of conversations and each agent's conversation files, without changing them.",
        );
        push_known_folder(
            &mut sources,
            "openclaw_skills",
            "OpenClaw global skills",
            home.join(".openclaw").join("skills"),
        );
        push_source(
            &mut sources,
            "openclaw_sessions",
            "OpenClaw conversations",
            home.join(".openclaw").join("sessions"),
            SourceMode::TextMetadata,
            "Reads OpenClaw's conversation history for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "openclaw_memory",
            "OpenClaw memory",
            home.join(".openclaw").join("memory"),
            SourceMode::TextMetadata,
            "Reads OpenClaw's memory files for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "nemoclaw_home",
            "NemoClaw/Hermes local state",
            home.join(".nemoclaw"),
            SourceMode::TextMetadata,
            "Reads NemoClaw and Hermes saved state to find workspace and project folders.",
        );
        push_source(
            &mut sources,
            "nemoclaw_sessions",
            "Hermes and NemoClaw conversations",
            home.join(".nemoclaw").join("sessions"),
            SourceMode::TextMetadata,
            "Reads NemoClaw and Hermes conversations for mentions of project folders.",
        );
        push_known_folder(
            &mut sources,
            "nemoclaw_skills",
            "NemoClaw user skills",
            home.join(".nemoclaw").join("skills"),
        );
        push_known_folder(
            &mut sources,
            "nemoclaw_sandboxes",
            "NemoClaw sandboxes",
            home.join(".nemoclaw").join("sandboxes"),
        );
        push_source(
            &mut sources,
            "hermes_home",
            "Hermes local configuration",
            home.join(".hermes"),
            SourceMode::TextMetadata,
            "Reads Hermes settings to find its workspace folders.",
        );
        push_source(
            &mut sources,
            "hermes_state_sessions",
            "Hermes conversation database",
            home.join(".hermes").join("state.db"),
            SourceMode::HermesState,
            "Reads Hermes conversations and messages without changing them.",
        );
        push_known_folder(
            &mut sources,
            "hermes_skills",
            "Hermes user skills",
            home.join(".hermes").join("skills"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_source(
            &mut sources,
            "continue_home",
            "Continue local configuration",
            home.join(".continue"),
            SourceMode::TextMetadata,
            "Reads Continue's settings and rules for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "roo_home",
            "Roo Code global rules",
            home.join(".roo"),
            SourceMode::TextMetadata,
            "Reads Roo Code's shared rule files for mentions of project folders.",
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_zed_sources(
            &mut sources,
            &home,
            env_path("APPDATA"),
            env_path("LOCALAPPDATA"),
        );
    }

    push_wsl_sources(&mut sources);

    if let Some(appdata) = env_path("APPDATA") {
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_vscode_like_sources(
            &mut sources,
            &appdata,
            "vscode",
            "Visual Studio Code",
            appdata.join("Code").join("User"),
        );
        push_vscode_like_sources(
            &mut sources,
            &appdata,
            "vscode_insiders",
            "Visual Studio Code Insiders",
            appdata.join("Code - Insiders").join("User"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_vscode_like_sources(
            &mut sources,
            &appdata,
            "vscodium",
            "VSCodium",
            appdata.join("VSCodium").join("User"),
        );
        push_source(
            &mut sources,
            "cursor_workspace_storage",
            "Cursor workspace storage",
            appdata.join("Cursor").join("User").join("workspaceStorage"),
            SourceMode::TextMetadata,
            "Reads Cursor's workspace files to find project folders.",
        );
        push_source(
            &mut sources,
            "cursor_global_state",
            "Cursor global state",
            appdata
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb"),
            SourceMode::SqliteMetadata,
            "Reads Cursor's saved state to find project folders.",
        );
        // Same DB, different reader: the in-IDE Composer/agent conversations live in
        // the small `composer.composerHeaders` metadata row, which the size-capped
        // generic SQLite reader above never reaches (the DB is hundreds of MB of chat
        // blobs). This dedicated, cap-free reader lists those conversations as
        // sessions and links each to its recorded workspace.
        push_source(
            &mut sources,
            "cursor_ide_chats",
            "Cursor in-IDE conversations",
            appdata
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb"),
            SourceMode::CursorIdeChats,
            "Reads Cursor's in-editor conversations to list them and link them to project folders.",
        );
        if let Some(home) = home_dir() {
            push_source(
                &mut sources,
                "cursor_project_transcripts",
                "Cursor project conversations",
                home.join(".cursor").join("projects"),
                SourceMode::CursorProjectTranscripts,
                "Reads Cursor's per-project agent conversations.",
            );
            push_known_folder(
                &mut sources,
                "cursor_skills",
                "Cursor user skills",
                home.join(".cursor").join("skills"),
            );
            push_known_folder(
                &mut sources,
                "cursor_skills_legacy",
                "Cursor legacy user skills",
                home.join(".cursor").join("skills-cursor"),
            );
        }
        // Every extension in EDITOR_AI_EXTENSIONS is switched off (RETIRED_APPS), so
        // this registers nothing today; Cursor's own sources above are unaffected.
        push_vscode_extension_ai_sources(
            &mut sources,
            "cursor",
            "Cursor",
            appdata.join("Cursor").join("User"),
        );
        // Switched off: see RETIRED_APPS. Kept so the app can come back.
        push_vscode_like_sources(
            &mut sources,
            &appdata,
            "windsurf",
            "Windsurf",
            appdata.join("Windsurf").join("User"),
        );
        push_vscode_like_sources(
            &mut sources,
            &appdata,
            "windsurf_next",
            "Windsurf Next",
            appdata.join("Windsurf - Next").join("User"),
        );
        push_source(
            &mut sources,
            "claude_app_sessions",
            "Claude desktop conversations",
            appdata.join("Claude").join("claude-code-sessions"),
            SourceMode::TextMetadata,
            "Reads the Claude desktop app's conversation files to find project folders.",
        );
        push_source(
            &mut sources,
            "claude_local_storage",
            "Claude local storage",
            appdata.join("Claude").join("Local Storage").join("leveldb"),
            SourceMode::TextMetadata,
            "Reads part of the Claude desktop app's saved data for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "claude_logs",
            "Claude desktop logs",
            appdata.join("Claude").join("logs"),
            SourceMode::TextMetadata,
            "Reads the Claude desktop app's logs for mentions of project folders.",
        );
        push_source(
            &mut sources,
            "claude_local_agent_sessions",
            "Claude agent conversations",
            appdata.join("Claude").join("local-agent-mode-sessions"),
            SourceMode::TextMetadata,
            "Reads Claude agent conversation files to find workspace folders.",
        );
        push_source(
            &mut sources,
            "antigravity_workspace_storage",
            "Antigravity workspace storage",
            appdata
                .join("Antigravity")
                .join("User")
                .join("workspaceStorage"),
            SourceMode::TextMetadata,
            "Reads Antigravity's workspace details to find project folders.",
        );
        push_vscode_extension_ai_sources(
            &mut sources,
            "antigravity",
            "Antigravity",
            appdata.join("Antigravity").join("User"),
        );
        push_source(
            &mut sources,
            "antigravity_ide_workspace_storage",
            "Antigravity IDE workspace storage",
            appdata
                .join("Antigravity IDE")
                .join("User")
                .join("workspaceStorage"),
            SourceMode::TextMetadata,
            "Reads Antigravity's workspace details to find project folders.",
        );
        push_vscode_extension_ai_sources(
            &mut sources,
            "antigravity_ide",
            "Antigravity IDE",
            appdata.join("Antigravity IDE").join("User"),
        );
    }
    sources
}

fn push_wsl_sources(sources: &mut Vec<DiscoverySource>) {
    #[cfg(windows)]
    push_wsl_sources_from(sources, wsl_distro_homes());
}

/// The `(distro, home)` pairs to register in-WSL AI-tool sources for. Respects the
/// WSL scan gate EXACTLY like [`wsl_distros`]: with scanning OFF this returns empty
/// and touches neither `wsl.exe` nor the filesystem, so no WSL source is ever
/// registered and no stopped distro can be cold-booted (the whole reason the gate
/// exists). Only when the user has opted in does it enumerate distros (cached
/// `wsl.exe --list`) and their `\\wsl.localhost\<distro>\home\*` user homes — the
/// same dynamic enumeration Hermes always used (never guessing distro names or
/// assuming the WSL username matches the Windows one).
#[cfg(windows)]
fn wsl_distro_homes() -> Vec<(String, PathBuf)> {
    // wsl_distros() is already gated (returns empty when scanning is off) and cached,
    // so this is the single choke point that keeps the gate honest for every caller.
    let mut out = Vec::new();
    for distro in wsl_distros() {
        let homes = PathBuf::from(format!(r"\\wsl.localhost\{distro}\home"));
        let Ok(entries) = fs::read_dir(&homes) else {
            continue;
        };
        for entry in entries.flatten() {
            let home = entry.path();
            if discovery_metadata_directory_exists(&home) {
                out.push((distro.clone(), home));
            }
        }
    }
    out
}

/// Register every in-WSL AI-tool source for each injected `(distro, home)` pair.
/// Split from [`wsl_distro_homes`] so source REGISTRATION is unit-testable with a
/// synthetic distro list: the sources are just UNC path strings, so the exact
/// per-app set can be asserted without a live distro or any filesystem access.
#[cfg(windows)]
fn push_wsl_sources_from(sources: &mut Vec<DiscoverySource>, homes: Vec<(String, PathBuf)>) {
    for (distro, home) in homes {
        push_wsl_home_sources(sources, &distro, &home);
    }
}

/// Register the full set of in-WSL AI-tool sources under ONE distro home. Mirrors
/// the Windows-host source set for each tool the owner runs inside WSL2, so a
/// Claude / Codex / OpenClaw / Hermes install living on the Linux side is detected
/// as completely as one on Windows — "quer em windows, quer em wsl2".
///
/// Antigravity and Cursor are deliberately NOT registered in-distro: they are
/// Windows-host GUI apps (no Linux build writes their stores), and a project a user
/// opens in them from inside WSL already surfaces on the Windows side — their
/// workspace registries record it with a `\\wsl.localhost\<distro>\…` folder URI,
/// which the Windows registry pass (`add_all_registry_projects`) reads directly.
/// Adding in-distro Cursor / Antigravity sources would only scan trees that never
/// exist there.
#[cfg(windows)]
fn push_wsl_home_sources(sources: &mut Vec<DiscoverySource>, distro: &str, home: &Path) {
    push_wsl_hermes_sources(sources, distro, home);
    push_wsl_claude_sources(sources, distro, home);
    push_wsl_codex_sources(sources, distro, home);
    // Switched off: see RETIRED_APPS (matched on the `openclaw` app token).
    push_wsl_openclaw_sources(sources, distro, home);
}

/// The `(tag, who)` a per-home WSL source uses: `tag` is a filesystem-safe
/// `<distro>_<user>` slug for unique source kinds, `who` a human label like
/// `WSL Ubuntu-24.04 (dev)`. Mirrors the naming [`push_wsl_hermes_sources`] builds.
#[cfg(windows)]
fn wsl_source_identity(distro: &str, home: &Path) -> (String, String) {
    let user = home
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("home");
    (
        format!("{}_{}", source_safe_name(distro), source_safe_name(user)),
        format!("WSL {distro} ({user})"),
    )
}

/// In-WSL Claude Code state under one distro home. The transcript store
/// (`~/.claude/projects/**/*.jsonl`) is registered under the SAME `claude_code_projects`
/// kind as the Windows source so every WSL transcript flows through the identical
/// parser and the per-file session-uuid dedup/title logic (`claude-session:<uuid>`) —
/// a transcript reached both on Windows (a `/mnt/c/…` project) and via
/// `\\wsl.localhost` then folds to one session instead of listing twice.
/// `~/.claude.json` (the deliberate-projects registry) is already read per WSL home
/// by `add_all_registry_projects`, so only the sessions + skills are added here.
#[cfg(windows)]
fn push_wsl_claude_sources(sources: &mut Vec<DiscoverySource>, distro: &str, home: &Path) {
    let (tag, who) = wsl_source_identity(distro, home);
    let claude_home = home.join(".claude");
    push_source(
        sources,
        "claude_code_projects",
        &format!("{who} Claude Code projects"),
        claude_home.join("projects"),
        SourceMode::TextMetadata,
        "Looks in Claude Code conversations inside WSL for the folders you worked in.",
    );
    push_known_folder(
        sources,
        &format!("wsl_{tag}_claude_skills"),
        &format!("{who} Claude user skills"),
        claude_home.join("skills"),
    );
}

/// In-WSL Codex state under one distro home. The rollout transcript stores are
/// registered under the SAME `codex_sessions` / `codex_archived_sessions` kinds as
/// the Windows sources so each rollout keeps its per-file uuid dedup key
/// (`codex-rollout:<uuid>`), the only thing that stops distinct archived rollouts
/// with an auto-generated (title, cwd) from folding, and so the `session_index.jsonl`
/// and `state_*.sqlite` retitle/cwd-link passes run identically. The index is
/// registered AFTER the two rollout stores (matching the Windows order) because it
/// only names rollouts already scanned into the session map. `codex_state` resolves
/// the live DB by the same newest `state_*.sqlite` glob (`codex_state_db_path` reads
/// `<home>/.codex` and `<home>/.codex/sqlite`) and opens it read-only with
/// `immutable=1` for the WSL share via `open_discovery_sqlite`.
#[cfg(windows)]
fn push_wsl_codex_sources(sources: &mut Vec<DiscoverySource>, distro: &str, home: &Path) {
    let (tag, who) = wsl_source_identity(distro, home);
    let codex_home = home.join(".codex");
    push_source(
        sources,
        "codex_sessions",
        &format!("{who} ChatGPT conversations"),
        codex_home.join("sessions"),
        SourceMode::TextMetadata,
        "Looks in ChatGPT (Codex) conversations inside WSL for the folders you worked in.",
    );
    push_source(
        sources,
        "codex_archived_sessions",
        &format!("{who} ChatGPT archived conversations"),
        codex_home.join("archived_sessions"),
        SourceMode::TextMetadata,
        "Looks in archived ChatGPT (Codex) conversations inside WSL too, so older ones still show up.",
    );
    push_source(
        sources,
        "codex_index",
        &format!("{who} ChatGPT conversation list"),
        codex_home.join("session_index.jsonl"),
        SourceMode::TextMetadata,
        "Reads ChatGPT's (Codex) list of conversations inside WSL to find project folders.",
    );
    push_source(
        sources,
        "codex_state",
        &format!("{who} ChatGPT thread state"),
        codex_home.join("state_5.sqlite"),
        SourceMode::SqliteMetadata,
        "Reads ChatGPT's (Codex) saved conversation details inside WSL, such as the folder each one worked in.",
    );
    push_known_folder(
        sources,
        &format!("wsl_{tag}_codex_skills"),
        &format!("{who} ChatGPT user skills"),
        codex_home.join("skills"),
    );
}

/// In-WSL OpenClaw state under one distro home — the full Windows set (home /
/// state DB / sessions / memory / skills) mirrored under `~/.openclaw`. Uses
/// per-home `wsl_<tag>_openclaw_*` kinds; every one still contains `openclaw`, so
/// they stay agent-gated by `is_agent_session_kind` and ranked by
/// `session_candidate_rank` exactly like the Windows OpenClaw sources. The state DB
/// is read via the `OpenClawState` mode, whose reader derives its per-agent sibling
/// DBs from the source path and opens every DB read-only through
/// `open_discovery_sqlite`, so the WSL share gets the `immutable=1` snapshot.
#[cfg(windows)]
fn push_wsl_openclaw_sources(sources: &mut Vec<DiscoverySource>, distro: &str, home: &Path) {
    let (tag, who) = wsl_source_identity(distro, home);
    let openclaw_home = home.join(".openclaw");
    push_source(
        sources,
        &format!("wsl_{tag}_openclaw_home"),
        &format!("{who} OpenClaw local state"),
        openclaw_home.clone(),
        SourceMode::TextMetadata,
        "Reads OpenClaw's saved state inside WSL to find workspace and project folders.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_openclaw_state_sessions"),
        &format!("{who} OpenClaw conversation database"),
        openclaw_home.join("state").join("openclaw.sqlite"),
        SourceMode::OpenClawState,
        "Reads OpenClaw's list of conversations and each agent's conversation files inside WSL, without changing them.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_openclaw_sessions"),
        &format!("{who} OpenClaw conversations"),
        openclaw_home.join("sessions"),
        SourceMode::TextMetadata,
        "Reads OpenClaw's conversation history inside WSL for mentions of project folders.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_openclaw_memory"),
        &format!("{who} OpenClaw memory"),
        openclaw_home.join("memory"),
        SourceMode::TextMetadata,
        "Reads OpenClaw's memory files inside WSL for mentions of project folders.",
    );
    push_known_folder(
        sources,
        &format!("wsl_{tag}_openclaw_skills"),
        &format!("{who} OpenClaw global skills"),
        openclaw_home.join("skills"),
    );
}

/// Every Hermes `state.db` under every WSL distro's home directories. Used by the removal
/// layer to find which DB(s) hold a project's sessions, regardless of whether the project
/// lives on the Linux home or a Windows-mounted drive (`/mnt/...`).
#[cfg(windows)]
pub fn wsl_hermes_state_dbs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for distro in wsl_distros() {
        let homes = PathBuf::from(format!(r"\\wsl.localhost\{distro}\home"));
        let Ok(entries) = fs::read_dir(&homes) else {
            continue;
        };
        for entry in entries.flatten() {
            let db = entry.path().join(".hermes").join("state.db");
            if discovery_metadata_file_exists(&db) {
                out.push(db);
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn wsl_hermes_state_dbs() -> Vec<PathBuf> {
    Vec::new()
}

/// Register the Hermes state under one WSL home as discovery sources. Hermes is a
/// chat agent that runs in WSL; its `sessions/sessions.json` holds Telegram /
/// Discord conversations that surface as independent (project-less) sessions.
#[cfg(windows)]
fn push_wsl_hermes_sources(sources: &mut Vec<DiscoverySource>, distro: &str, home: &Path) {
    let user = home
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("home");
    let tag = format!("{}_{}", source_safe_name(distro), source_safe_name(user));
    let who = format!("WSL {distro} ({user})");
    push_source(
        sources,
        &format!("wsl_{tag}_hermes_sessions"),
        &format!("{who} Hermes conversations"),
        home.join(".hermes").join("sessions"),
        SourceMode::TextMetadata,
        "Reads Hermes conversations inside WSL when WSL is available.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_hermes_state_sessions"),
        &format!("{who} Hermes conversation database"),
        home.join(".hermes").join("state.db"),
        SourceMode::HermesState,
        "Reads Hermes conversation details and messages inside WSL, without changing them.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_hermes_config"),
        &format!("{who} Hermes configuration"),
        home.join(".hermes").join("config.yaml"),
        SourceMode::TextMetadata,
        "Reads Hermes settings inside WSL to find its workspace folders.",
    );
    push_source(
        sources,
        &format!("wsl_{tag}_hermes_memories"),
        &format!("{who} Hermes memories"),
        home.join(".hermes").join("memories"),
        SourceMode::TextMetadata,
        "Reads Hermes memory files inside WSL for mentions of project folders.",
    );
    push_known_folder(
        sources,
        &format!("wsl_{tag}_hermes_skills"),
        &format!("{who} Hermes skills"),
        home.join(".hermes").join("skills"),
    );
    push_known_folder(
        sources,
        &format!("wsl_{tag}_hermes_sandboxes"),
        &format!("{who} Hermes sandboxes"),
        home.join(".hermes").join("sandboxes"),
    );
}

fn source_safe_name(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// An AI app Code Hangar has switched off. See [`RETIRED_APPS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetiredApp {
    /// The app id used by [`detect_installed_apps`] and the frontend lists.
    pub id: &'static str,
    /// The app's name, for messages and tests.
    pub label: &'static str,
    /// Source kinds of the app's own stores: a kind equal to one of these, or
    /// starting with it followed by `_`, belongs to the app.
    source_prefixes: &'static [&'static str],
    /// Source kinds of the app as an extension inside another editor (for
    /// example `cursor_cline_tasks`): a kind equal to one of these, or ending
    /// with `_` followed by it, belongs to the app.
    extension_suffixes: &'static [&'static str],
    /// The app token of the app's WSL sources (`wsl_<distro>_<user>_<token>_…`).
    /// A WSL kind is matched only on its app token ([`wsl_kind_app_token`]), never
    /// on the distro or user segments.
    wsl_app_tokens: &'static [&'static str],
}

/// AI apps switched off on 27 Nov 2026 (owner decisions): Code Hangar only claims
/// to understand AI apps that were tested on a real install with real data. These
/// thirteen never were: first seven, then Kilo Code and Sourcegraph Cody, then VS Code,
/// VS Code Insiders, GitHub Copilot and OpenClaw (installed on the owner's PC, but their
/// stores held almost nothing, so their readers were never tested on real data).
/// They are switched off, not deleted. Their readers and parser tests stay,
/// but Code Hangar no longer registers any of their discovery sources
/// ([`push_source`], [`push_known_folder`], [`editor_workspace_dirs`]), never
/// reports them as installed on Windows or in WSL ([`detect_installed_apps`],
/// `hangar_api::detect_installed_apps`), and no app list shows them.
///
/// Stores shared with a kept app are not affected: Antigravity's `~/.gemini/antigravity*`
/// sources stay (only Gemini CLI's `~/.gemini/tmp` checkpoints are off), Cursor's and
/// Antigravity's own workspace stores stay (only the extensions hosted in them are off),
/// and Hermes/NemoClaw stays (OpenClaw is matched on its own `openclaw` token only).
/// Protection of these apps' own folders and files (hangar-protect) is unchanged, and
/// their instruction files are still recognised inside a project.
///
/// To bring an app back after testing it on a real install: delete its row here,
/// update `retired_apps_are_never_registered_detected_or_listed`, and add it back to
/// `apps/desktop/src/app-support.ts` and `docs/supported-ai-apps.md`.
pub const RETIRED_APPS: &[RetiredApp] = &[
    RetiredApp {
        id: "cline",
        label: "Cline",
        source_prefixes: &[],
        extension_suffixes: &["cline_tasks"],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "roo",
        label: "Roo Code",
        source_prefixes: &["roo_home"],
        extension_suffixes: &["roo_tasks"],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "continue",
        label: "Continue",
        source_prefixes: &["continue_home"],
        extension_suffixes: &["continue_extension"],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        // Also covers Windsurf Next (`windsurf_next_*`).
        id: "windsurf",
        label: "Windsurf",
        source_prefixes: &["windsurf"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "gemini",
        label: "Gemini CLI",
        source_prefixes: &["gemini_cli"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "zed",
        label: "Zed",
        source_prefixes: &["zed"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "vscodium",
        label: "VSCodium",
        source_prefixes: &["vscodium"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    // Added on 27 Nov 2026 by the same rule: never tested on a real install.
    RetiredApp {
        id: "kilo",
        label: "Kilo Code",
        source_prefixes: &[],
        extension_suffixes: &["kilo_tasks"],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "cody",
        label: "Sourcegraph Cody",
        source_prefixes: &[],
        extension_suffixes: &["cody"],
        wsl_app_tokens: &[],
    },
    // Added on 27 Nov 2026: installed on the owner's PC, never tested on real data.
    // VS Code Insiders comes before VS Code so its own kinds name it.
    RetiredApp {
        id: "vscode_insiders",
        label: "VS Code Insiders",
        source_prefixes: &["vscode_insiders"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "vscode",
        label: "VS Code",
        source_prefixes: &["vscode"],
        extension_suffixes: &[],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        // The Copilot extension in every host editor (`cursor_copilot_chat`,
        // `antigravity_copilot`) and `~/.copilot/skills` (`copilot_skills`).
        id: "copilot",
        label: "GitHub Copilot",
        source_prefixes: &["copilot"],
        extension_suffixes: &["copilot_chat", "copilot"],
        wsl_app_tokens: &[],
    },
    RetiredApp {
        id: "openclaw",
        label: "OpenClaw",
        source_prefixes: &["openclaw"],
        extension_suffixes: &[],
        wsl_app_tokens: &["openclaw"],
    },
];

/// The app token of a WSL source kind (`wsl_<distro>_<user>_<app>_…`), or `None` for
/// any other kind. The distro and user segments are free text (a user called `roo`
/// or `openclaw`), and the tail after the app token (`sessions`, `state`, `home`…)
/// never names an app, so the LAST known app token is the source's app.
fn wsl_kind_app_token(kind: &str) -> Option<&'static str> {
    if !kind.starts_with("wsl_") {
        return None;
    }
    kind.split('_').rev().find_map(|token| match token {
        "hermes" => Some("hermes"),
        "nemoclaw" => Some("nemoclaw"),
        "openclaw" => Some("openclaw"),
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    })
}

/// The switched-off app a discovery source kind (or editor id such as
/// `windsurf_next`) belongs to, if any. A kind that starts with `wsl_` is matched
/// only on its app token ([`wsl_kind_app_token`]): those kinds carry distro and user
/// names that could look like an app name.
pub fn retired_app_for_source_kind(kind: &str) -> Option<&'static RetiredApp> {
    if kind.starts_with("wsl_") {
        let token = wsl_kind_app_token(kind)?;
        return RETIRED_APPS
            .iter()
            .find(|app| app.wsl_app_tokens.contains(&token));
    }
    RETIRED_APPS.iter().find(|app| {
        app.source_prefixes.iter().any(|prefix| {
            kind == *prefix
                || kind
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('_'))
        }) || app.extension_suffixes.iter().any(|suffix| {
            kind == *suffix
                || kind
                    .strip_suffix(suffix)
                    .is_some_and(|rest| rest.ends_with('_'))
        })
    })
}

/// Whether a discovery source kind belongs to a switched-off app ([`RETIRED_APPS`]).
pub fn is_retired_source_kind(kind: &str) -> bool {
    retired_app_for_source_kind(kind).is_some()
}

/// Whether an installed-app id (host, or WSL as `wsl:<id>`) is a switched-off app
/// ([`RETIRED_APPS`]).
pub fn is_retired_app(id: &str) -> bool {
    let id = id.strip_prefix("wsl:").unwrap_or(id);
    RETIRED_APPS.iter().any(|app| app.id == id) || is_retired_source_kind(id)
}

// The same known editor locations drive workspace attribution and cheap local
// data detection. A matching store is evidence of local data, not proof that an
// executable remains installed or that the editor's AI features were used.
const EDITOR_STORES: &[(&str, &str, &str)] = &[
    ("vscode", "VS Code", "Code"),
    ("vscode_insiders", "VS Code Insiders", "Code - Insiders"),
    ("vscodium", "VSCodium", "VSCodium"),
    ("cursor", "Cursor", "Cursor"),
    ("windsurf", "Windsurf", "Windsurf"),
    ("windsurf_next", "Windsurf Next", "Windsurf - Next"),
    ("antigravity", "Antigravity", "Antigravity"),
    ("antigravity", "Antigravity IDE", "Antigravity IDE"),
];

const EDITOR_AI_EXTENSIONS: &[(&str, &str, &str)] = &[
    (
        "cline_tasks",
        "saoudrizwan.claude-dev",
        "Cline task history",
    ),
    (
        "roo_tasks",
        "rooveterinaryinc.roo-cline",
        "Roo Code task history",
    ),
    ("kilo_tasks", "kilocode.kilo-code", "Kilo Code task history"),
    (
        "continue_extension",
        "continue.continue",
        "Continue extension state",
    ),
    (
        "copilot_chat",
        "github.copilot-chat",
        "GitHub Copilot Chat state",
    ),
    ("copilot", "github.copilot", "GitHub Copilot state"),
    ("cody", "sourcegraph.cody-ai", "Sourcegraph Cody state"),
];

fn editor_workspace_dirs(appdata: &Path) -> Vec<(PathBuf, &'static str)> {
    EDITOR_STORES
        .iter()
        .filter(|&&(id, _, _)| !is_retired_source_kind(id))
        .map(|&(id, _, directory)| (appdata.join(directory).join("User"), id))
        .collect()
}

fn editor_local_data_apps(appdata: Option<&Path>) -> Vec<hangar_core::InstalledApp> {
    let exists = |directory: &str, extension: Option<&str>| {
        appdata.is_some_and(|appdata| {
            let mut path = appdata.join(directory).join("User");
            if let Some(extension) = extension {
                path = path.join("globalStorage").join(extension);
            }
            discovery_metadata_entry_exists(&path)
        })
    };
    // Switched-off editors (RETIRED_APPS) are neither listed nor used as evidence
    // that a kept extension has data: Copilot data only inside Windsurf is not shown.
    let kept_stores = || {
        EDITOR_STORES
            .iter()
            .filter(|&&(id, _, _)| !is_retired_source_kind(id))
    };
    let mut apps = kept_stores()
        .filter(|entry| matches!(entry.0, "vscode" | "vscode_insiders" | "vscodium"))
        .map(|&(id, label, directory)| hangar_core::InstalledApp {
            id: id.to_string(),
            label: label.to_string(),
            present: exists(directory, None),
        })
        .collect::<Vec<_>>();
    for &(suffix, extension, _) in EDITOR_AI_EXTENSIONS {
        let id = suffix.split('_').next().unwrap_or(suffix);
        if is_retired_app(id) {
            continue;
        }
        let label = extension_app_for_source(suffix).unwrap_or(id);
        let present = kept_stores().any(|&(_, _, directory)| exists(directory, Some(extension)));
        if let Some(existing) = apps.iter_mut().find(|app| app.id == id) {
            existing.present |= present;
        } else {
            apps.push(hangar_core::InstalledApp {
                id: id.to_string(),
                label: label.to_string(),
                present,
            });
        }
    }
    apps
}

fn push_vscode_like_sources(
    sources: &mut Vec<DiscoverySource>,
    _appdata: &Path,
    prefix: &str,
    label: &str,
    user_dir: PathBuf,
) {
    let workspace_kind = format!("{prefix}_workspace_storage");
    let workspace_label = format!("{label} workspace storage");
    let workspace_detail =
        format!("Reads {label} workspace storage for folder paths and extension-local AI state.");
    push_source(
        sources,
        &workspace_kind,
        &workspace_label,
        user_dir.join("workspaceStorage"),
        SourceMode::TextMetadata,
        &workspace_detail,
    );

    let global_kind = format!("{prefix}_global_state");
    let global_label = format!("{label} global state");
    let global_detail =
        format!("Reads {label} global state database for workspace path references.");
    push_source(
        sources,
        &global_kind,
        &global_label,
        user_dir.join("globalStorage").join("state.vscdb"),
        SourceMode::SqliteMetadata,
        &global_detail,
    );

    push_vscode_extension_ai_sources(sources, prefix, label, user_dir);
}

fn push_vscode_extension_ai_sources(
    sources: &mut Vec<DiscoverySource>,
    prefix: &str,
    label: &str,
    user_dir: PathBuf,
) {
    let global_storage = user_dir.join("globalStorage");
    for &(suffix, extension_dir, extension_label) in EDITOR_AI_EXTENSIONS {
        let kind = format!("{prefix}_{suffix}");
        let source_label = format!("{label} {extension_label}");
        let detail = format!(
            "Reads {extension_label} data saved by {label} for mentions of project folders."
        );
        push_source(
            sources,
            &kind,
            &source_label,
            global_storage.join(extension_dir),
            SourceMode::TextMetadata,
            &detail,
        );
    }
}

fn push_zed_sources(
    sources: &mut Vec<DiscoverySource>,
    home: &Path,
    appdata: Option<PathBuf>,
    localappdata: Option<PathBuf>,
) {
    for (kind, label, path) in [
        (
            "zed_config_conversations",
            "Zed config conversations",
            home.join(".config").join("zed").join("conversations"),
        ),
        (
            "zed_data_conversations",
            "Zed data conversations",
            home.join(".local")
                .join("share")
                .join("zed")
                .join("conversations"),
        ),
    ] {
        push_source(
            sources,
            kind,
            label,
            path,
            SourceMode::TextMetadata,
            "Reads Zed's agent conversations to find project folders.",
        );
    }
    if let Some(appdata) = appdata {
        push_source(
            sources,
            "zed_windows_roaming_conversations",
            "Zed Windows roaming conversations",
            appdata.join("Zed").join("conversations"),
            SourceMode::TextMetadata,
            "Reads Zed's conversation details to find project folders.",
        );
    }
    if let Some(localappdata) = localappdata {
        push_source(
            sources,
            "zed_windows_local_conversations",
            "Zed Windows local conversations",
            localappdata.join("Zed").join("conversations"),
            SourceMode::TextMetadata,
            "Reads Zed's conversation details to find project folders.",
        );
    }
}

fn push_known_folder(sources: &mut Vec<DiscoverySource>, kind: &str, label: &str, path: PathBuf) {
    // Switched-off apps (RETIRED_APPS) keep their registration calls so they can
    // come back with a one-line change, but nothing of theirs is registered.
    if is_retired_source_kind(kind) {
        return;
    }
    sources.push(DiscoverySource {
        kind: kind.to_string(),
        label: label.to_string(),
        path: on_disk_spelling(path),
        detail: Some("Quick look for project files at the top level.".to_string()),
        mode: SourceMode::KnownFolder,
    });
}

/// The spelling a known folder has on disk. The known folders are written in code
/// ("projects", "dev"), and a project found inside one kept that spelling: live walk of
/// 13 Nov 2026, `C:\Users\...\Projects\notes-app` was added as `…\projects\notes-app` and
/// every question showed the wrong name. Only the last three parts (the ones written in
/// code; the user folder comes from Windows) are matched, by listing their parent, and
/// only on a local drive: a WSL or network path keeps its spelling, and a part that isn't
/// there keeps it too.
fn on_disk_spelling(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    let local_drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    if !local_drive {
        return path;
    }
    let parts: Vec<std::ffi::OsString> = path
        .components()
        .map(|part| part.as_os_str().to_os_string())
        .collect();
    if parts.len() < 2 {
        return path;
    }
    let first_matched = parts.len().saturating_sub(3).max(2);
    let mut out = PathBuf::new();
    for (index, part) in parts.iter().enumerate() {
        if index >= first_matched {
            let wanted = part.to_string_lossy();
            let found = fs::read_dir(&out).ok().and_then(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name())
                    .find(|name| name.to_string_lossy().eq_ignore_ascii_case(&wanted))
            });
            match found {
                Some(name) => out.push(name),
                None => out.push(part),
            }
        } else {
            out.push(part);
        }
    }
    out
}

fn push_known_folder_if_dir(
    sources: &mut Vec<DiscoverySource>,
    kind: &str,
    label: &str,
    path: PathBuf,
) {
    if discovery_metadata_directory_exists(&path)
        && sources.iter().all(|existing| existing.path != path)
    {
        push_known_folder(sources, kind, label, path);
    }
}

fn push_source(
    sources: &mut Vec<DiscoverySource>,
    kind: &str,
    label: &str,
    path: PathBuf,
    mode: SourceMode,
    detail: &str,
) {
    // See push_known_folder: a switched-off app's source is never registered.
    if is_retired_source_kind(kind) {
        return;
    }
    sources.push(DiscoverySource {
        kind: kind.to_string(),
        label: label.to_string(),
        path,
        detail: Some(detail.to_string()),
        mode,
    });
}

fn scan_discovery_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    match source.mode {
        SourceMode::KnownFolder => {
            // Not reported: these folders never hold a conversation, and the app
            // reads a flag on this report as "some conversations may be missing".
            // A folder search reports its own folder's limit (`deep_scan_root`).
            scan_known_folder_source(source, candidates);
            None
        }
        SourceMode::TextMetadata => scan_text_metadata_source(source, candidates, sessions),
        SourceMode::SqliteMetadata => {
            // A metadata database past its size cap is skipped on purpose: the one
            // such store with conversations (Cursor's) has its own reader below.
            scan_sqlite_metadata_source(source, candidates, sessions);
            None
        }
        SourceMode::OpenCodeState => scan_opencode_state_source(source, candidates, sessions),
        SourceMode::CursorProjectTranscripts => {
            scan_cursor_project_transcripts_source(source, candidates, sessions)
        }
        SourceMode::CursorIdeChats => scan_cursor_ide_chats_source(source, candidates, sessions),
        SourceMode::HermesState => scan_hermes_state_source(source, candidates, sessions),
        SourceMode::OpenClawState => scan_openclaw_state_source(source, candidates, sessions),
    }
}

fn scan_known_folder_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
) {
    scan_folder_source(
        source,
        candidates,
        FolderScanLimits {
            max_depth: KNOWN_ROOT_DEPTH,
            max_dirs: KNOWN_ROOT_MAX_DIRS,
            max_duration: None,
        },
        "folder_marker",
        0,
        false,
    );
}

/// Walk a folder for project markers. Stopping at the folder or time limit with
/// folders still waiting is reported as a cut-off; the depth limit is part of
/// what a folder search is, not a cut-off.
fn scan_folder_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    limits: FolderScanLimits,
    source_signal_kind: &'static str,
    extra_score: u64,
    include_root: bool,
) -> Option<CutOff> {
    // The walk reaches each folder once, so remembering what it checked only costs
    // memory: a folder search of ~1.15M entries held ~250-350 MB of it. The checks
    // made after the walk, which repeat, keep the scan's memo.
    let _walk = ScanFolderMemo::suspend();
    let started = Instant::now();
    let mut queue = VecDeque::from([(source.path.clone(), 0_usize)]);
    let mut visited = 0_usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= limits.max_dirs {
            return Some(CutOff::size(false));
        }
        if limits
            .max_duration
            .is_some_and(|budget| started.elapsed() >= budget)
        {
            return Some(CutOff::time(false));
        }
        // Stopped: the walk ends here; the caller drops the whole report.
        if discovery_cancelled() {
            return Some(CutOff::time(false));
        }
        if !discovery_directory_listable_now(&dir) {
            continue;
        }
        visited += 1;
        if depth > 0 || include_root {
            add_directory_if_project(candidates, &dir, source, source_signal_kind, extra_score);
        }
        if depth >= limits.max_depth {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if !is_traversable_dir_entry(&entry) {
                continue;
            }
            queue.push_back((entry.path(), depth + 1));
        }
    }
    None
}

fn scan_text_metadata_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    scan_text_metadata_source_with_limits(
        source,
        candidates,
        sessions,
        SOURCE_SCAN_BUDGET,
        SOURCE_SCAN_MAX_FILES,
    )
}

/// Read a text store's files (newest first, folder level by folder level) until
/// the time budget or the file cap. Either one stopping early is a cut-off, and
/// it says whether a file that could be a conversation was left unread.
fn scan_text_metadata_source_with_limits(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    budget: Duration,
    max_files: usize,
) -> Option<CutOff> {
    if discovery_metadata_file_exists(&source.path) {
        scan_metadata_file(&source.path, source, candidates, sessions);
        return None;
    }
    // One file past the cap, so "the store held exactly as many files as one scan reads" can be
    // told apart from "there was more". Reading the extra entry costs one directory entry and
    // never changes what is read.
    let files = bounded_metadata_files(&source.path, SOURCE_SCAN_DEPTH, max_files + 1);
    let at_file_cap = files.len() > max_files;
    let files = &files[..files.len().min(max_files)];
    let inspected = scan_text_metadata_files(files, source, candidates, sessions, budget);
    let out_of_time = inspected < files.len();
    if !out_of_time && !at_file_cap {
        return None;
    }
    // The cap came only after every conversation (Claude) or every conversation's
    // notes (Antigravity) was read: what is left are files those conversations made
    // for themselves (sub-agent runs, tool output, internal logs). Reporting that as
    // "may be missing projects" put a warning on every Find all on the real machine
    // (20 Nov), and reading them only added noise (a project's own subfolders), so it
    // is not a cut-off.
    if !out_of_time && file_cap_came_after_every_transcript(source, files) {
        return None;
    }
    let unread_conversation = files[inspected..]
        .iter()
        .any(|file| file_may_list_conversations(file, &source.kind));
    let capped_conversations = at_file_cap
        && source_can_list_conversations(source)
        && !file_cap_came_after_every_transcript(source, files);
    let conversations = unread_conversation || capped_conversations;
    Some(if out_of_time {
        CutOff::time(conversations)
    } else {
        CutOff::size(conversations)
    })
}

/// Whether the file cap was reached only after every conversation was collected.
/// Known for Claude Code alone: its conversations are exactly
/// `projects/<project>/<id>.jsonl`, and the walk collects a whole folder level
/// before the next, so once the last file collected sits deeper than that, every
/// transcript is already in the list (on the real machine the cap stopped among
/// 5,482 files nested inside conversation folders, after all 58 transcripts).
fn file_cap_came_after_every_transcript(source: &DiscoverySource, files: &[PathBuf]) -> bool {
    // Antigravity's brain keeps one folder per conversation, `brain/<id>/<note>`,
    // and everything deeper is that conversation's own working files.
    matches!(
        source.kind.as_str(),
        "claude_code_projects" | "gemini_antigravity_brain" | "gemini_antigravity_ide_brain"
    ) && files.last().is_some_and(|last| {
        last.strip_prefix(&source.path)
            .is_ok_and(|relative| relative.components().count() > 2)
    })
}

fn scan_text_metadata_files(
    files: &[PathBuf],
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    budget: Duration,
) -> usize {
    let started = Instant::now();
    let mut inspected = 0;
    for file in files {
        if started.elapsed() >= budget || discovery_cancelled() {
            break;
        }
        scan_metadata_file(file, source, candidates, sessions);
        inspected += 1;
    }
    inspected
}

/// The rollout/transcript kinds whose project is EXCLUSIVELY the recorded `cwd`
/// (never a path scraped from the message body). Codex archived rollouts share
/// the identical `session_meta` shape as live ones, so they belong here too —
/// otherwise they fall through to the generic body-scraping branch that can link
/// arbitrary dirs mentioned in the conversation.
fn is_cwd_only_session_kind(kind: &str) -> bool {
    kind == "codex_sessions"
        || kind == "codex_archived_sessions"
        || kind == "claude_code_projects"
        || kind == "omp_sessions"
}

/// List one cwd-only rollout/transcript as a session and wire up its project
/// links (candidate + markers + recent-activity) exactly as the normal in-budget
/// path does. `cwd` is the raw recorded working dir (or `None`); the same
/// explicit-cwd/existence policy is applied here so the oversize path and the normal
/// path stay behaviourally identical. Factored out so the oversize gate can reuse
/// it after a bounded head probe instead of dropping the session entirely. `list`
/// is false for a file that is part of another conversation (a Codex sub-agent):
/// its folder still counts as work done there, but it is not listed.
fn link_cwd_only_session(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    cwd: Option<PathBuf>,
    list: bool,
) {
    let paths: Vec<PathBuf> = cwd
        .filter(|path| {
            !outside_discovery_scope(path)
                && discovery_metadata_directory_exists(path)
                && is_explicit_session_cwd_link_path(path)
        })
        .into_iter()
        .collect();
    if list && should_list_session_file(source_file, &source.kind) {
        let display_name = (source.kind == "omp_sessions")
            .then(|| omp_session_title(source_file))
            .flatten();
        add_session_candidate_with_display(
            sessions,
            source_file,
            source,
            &paths,
            display_name,
            None,
        );
    }
    for path in &paths {
        add_candidate(
            candidates,
            path,
            source,
            "session_path",
            "AI session working directory",
            Some(display_path(source_file)),
            32,
        );
        add_marker_signals(candidates, path);
        add_activity_signal(candidates, path, source_file, "session_recent_activity");
    }
}

fn omp_session_title(path: &Path) -> Option<String> {
    let text = read_text_prefix(path, SOURCE_FILE_BYTES)?;
    text.lines().take(4).find_map(|line| {
        let value = serde_json::from_str::<serde_json::Value>(line).ok()?;
        (value.get("type").and_then(serde_json::Value::as_str) == Some("title"))
            .then(|| value.get("title").and_then(serde_json::Value::as_str))
            .flatten()
            .map(str::to_string)
    })
}

fn scan_metadata_file(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    if !discovery_metadata_file_exists(source_file) {
        return;
    }
    if is_openclaw_sessions_file(source_file, &source.kind) {
        scan_openclaw_sessions_file(source_file, source, candidates, sessions);
        return;
    }
    if is_hermes_sessions_file(source_file, &source.kind) {
        scan_hermes_sessions_file(source_file, source, candidates, sessions);
        return;
    }
    // Second Antigravity IDE store: a conversation whose UUID also exists in the main
    // `~/.gemini/antigravity` store is the SAME conversation reached via a second path.
    // Drop it here so it is not double-listed; only the IDE-unique conversations
    // (verified: 2 of 29 on the real machine) survive to be surfaced below.
    if is_antigravity_ide_conversation_file(source_file, &source.kind)
        && antigravity_conversation_is_in_main_store(source_file)
    {
        return;
    }
    // Antigravity moves the live conversation into `conversations/<uuid>.db`; that
    // database (not the frozen brain `transcript.jsonl`) is the real, current chat.
    // Surface it as the session and link it from its own step payloads. Each store
    // has its OWN summaries proto, so pick the one that sits beside this conversation.
    if is_antigravity_conversation_db(source_file) {
        let proto_map = antigravity_proto_map_for(source_file);
        scan_antigravity_conversation_db(source_file, source, candidates, sessions, &proto_map);
        return;
    }
    // Codex's session index carries the only user-visible name a rollout has;
    // apply those names to the rollout sessions scanned before it (the index
    // source is registered after the sessions sources). NOT a diverting branch:
    // the generic pass below still extracts any project paths the index holds.
    if source.kind == "codex_index" {
        apply_codex_index_thread_names(source_file, sessions);
    }
    if looks_like_sqlite_metadata_file(source_file) {
        scan_sqlite_metadata_file(source_file, source, candidates, sessions);
    }
    // A Codex sub-agent is part of the conversation that spawned it, which is listed
    // on its own (see `CodexRolloutHead::subagent`). Its first line says so, so the
    // rest of the file is never read, and it is not listed. Its folder still becomes
    // a project candidate when nothing recorded it yet; otherwise it adds nothing.
    // On the real machine every sub-agent folder was also a top-level rollout's
    // folder, and the per-folder checks for the 1,133 live rollouts took 10-16 s
    // under load against a 12 s budget, three quarters of it repeating sub-agent links.
    if source.kind == "codex_sessions" || source.kind == "codex_archived_sessions" {
        if let Some(head) = codex_rollout_head(source_file).filter(|head| head.subagent) {
            let folder_known = head
                .cwd
                .as_ref()
                .is_some_and(|cwd| candidates.contains_key(&candidate_key(cwd)));
            if !folder_known {
                link_cwd_only_session(source_file, source, candidates, sessions, head.cwd, false);
            }
            return;
        }
    }
    if fs::symlink_metadata(source_file)
        .map(|metadata| metadata.len() > SOURCE_TEXT_METADATA_MAX_BYTES)
        .unwrap_or(true)
    {
        // Oversized: the full-text scan is skipped, but a rollout/transcript still
        // records its `cwd` in the head. Without this a 425 MB Claude transcript's
        // empty-link candidate is DROPPED for `claude_code_projects` (not a loose
        // kind → `add_session_candidate` refuses it) so 7/20 real Claude sessions
        // vanished; a Codex oversized rollout listed but lost its project link.
        // Recover the link with a bounded head probe (line-aware, ~1 MiB cap).
        if is_cwd_only_session_kind(&source.kind) {
            let cwd = probe_session_cwd(source_file);
            link_cwd_only_session(source_file, source, candidates, sessions, cwd, true);
            return;
        }
        if should_list_session_file(source_file, &source.kind) {
            add_session_candidate(sessions, source_file, source, &[]);
        }
        return;
    }
    let Some(text) = read_text_prefix(source_file, SOURCE_FILE_BYTES) else {
        if should_list_session_file(source_file, &source.kind) {
            add_session_candidate(sessions, source_file, source, &[]);
        }
        return;
    };
    let decoded = percent_decode_lossy(&text);
    // A Codex or Claude Code session's project is ONLY its recorded `cwd`. Scraping
    // every path mentioned in the transcript body would wrongly add a session's
    // subfolders (e.g. cwd `…\ParentProject` would also add
    // `…\ParentProject\nested-module`) as separate projects. Each conversation is
    // LISTED as a session linked to its cwd — Claude Code's `claude_code_projects`
    // transcripts were previously not listable, so the live conversation never
    // surfaced. A scratch/absent cwd yields no project (still a loose session).
    if is_cwd_only_session_kind(&source.kind) {
        // The common case: `cwd` is in the 64 KB prefix already read. If it is not
        // (a Claude transcript can front-load ~107 KB of cwd-less `queue-operation`
        // records before the first `cwd`), fall back to the line-aware bounded
        // probe that keeps reading whole lines up to ~1 MiB. The raw cwd is passed
        // through unfiltered; `link_cwd_only_session` applies the scratch/existence
        // policy so this stays identical to the previous inline logic.
        let cwd = extract_session_cwd(&text).or_else(|| probe_session_cwd(source_file));
        link_cwd_only_session(source_file, source, candidates, sessions, cwd, true);
        return;
    }
    let report_dirs = extract_agent_report_directories(&decoded)
        .into_iter()
        .filter(|path| is_session_project_link_path(path, true))
        .collect::<Vec<_>>();
    let report_paths = report_dirs
        .iter()
        .map(|path| candidate_key(path))
        .collect::<BTreeSet<_>>();
    let paths = if !report_dirs.is_empty() {
        report_dirs
    } else if let Some(cwd) =
        extract_session_cwd(&text).filter(|path| is_session_project_link_path(path, false))
    {
        vec![cwd]
    } else {
        extract_existing_directories(&text)
            .into_iter()
            .filter(|path| is_session_project_link_path(path, false))
            .collect::<Vec<_>>()
    };
    if should_list_session_file(source_file, &source.kind) {
        add_session_candidate(sessions, source_file, source, &paths);
    }
    for path in paths {
        let is_explicit_report_path = report_paths.contains(&candidate_key(&path));
        add_candidate(
            candidates,
            &path,
            source,
            if is_explicit_report_path {
                "agent_report_path"
            } else {
                "session_path"
            },
            if is_explicit_report_path {
                "Listed by local agent project report"
            } else {
                "Referenced by local session metadata"
            },
            Some(display_path(source_file)),
            if is_explicit_report_path { 40 } else { 32 },
        );
        add_marker_signals(candidates, &path);
        add_activity_signal(candidates, &path, source_file, "session_recent_activity");
    }
}

fn scan_cursor_project_transcripts_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    scan_cursor_project_transcripts_source_with_budget(
        source,
        candidates,
        sessions,
        SOURCE_SCAN_BUDGET,
    )
}

fn scan_cursor_project_transcripts_source_with_budget(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    budget: Duration,
) -> Option<CutOff> {
    if !discovery_metadata_directory_exists(&source.path) {
        return None;
    }
    let started = Instant::now();
    let Ok(project_entries) = fs::read_dir(&source.path) else {
        return None;
    };
    for project_entry in project_entries.flatten() {
        // Projects not reached yet may hold conversations.
        if started.elapsed() >= budget || discovery_cancelled() {
            return Some(CutOff::time(true));
        }
        let project_dir = project_entry.path();
        if !discovery_metadata_directory_exists(&project_dir) {
            continue;
        }
        let transcripts_dir = project_dir.join("agent-transcripts");
        if !discovery_metadata_directory_exists(&transcripts_dir) {
            continue;
        }
        let project_path = decode_cursor_project_store_dir(&project_dir);
        let project_label = project_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .or_else(|| {
                project_dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(cursor_store_label)
            })
            .unwrap_or_else(|| "Cursor conversation".to_string());

        let Ok(session_entries) = fs::read_dir(&transcripts_dir) else {
            continue;
        };
        for session_entry in session_entries.flatten() {
            let session_dir = session_entry.path();
            if !discovery_metadata_directory_exists(&session_dir) {
                continue;
            }
            let Some(session_id) = session_dir
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Some(session_file) = cursor_main_transcript_file(&session_dir, &session_id) else {
                continue;
            };
            let mut linked_paths = BTreeSet::new();
            // The transcript's own folder decides when it names one (FN-16); the
            // store name, read from the disk, only when it doesn't.
            let cwd = read_session_prefix(&session_file, SOURCE_FILE_BYTES)
                .and_then(|text| extract_session_cwd(&text))
                .filter(|path| is_session_project_link_path(path, false));
            if let Some(cwd) = cwd {
                linked_paths.insert(cwd);
            } else if let Some(path) = project_path.as_ref() {
                if is_session_project_link_path(path, false) {
                    linked_paths.insert(path.clone());
                }
            }
            let linked_paths = linked_paths.into_iter().collect::<Vec<_>>();
            for path in &linked_paths {
                add_candidate(
                    candidates,
                    path,
                    source,
                    "cursor_transcript_path",
                    "Referenced by local Cursor transcript metadata",
                    Some(display_path(&session_file)),
                    34,
                );
                add_marker_signals(candidates, path);
                add_activity_signal(candidates, path, &session_file, "session_recent_activity");
            }
            add_session_candidate_with_display(
                sessions,
                &session_file,
                source,
                &linked_paths,
                Some(cursor_session_display_name(&project_label, &session_id)),
                None,
            );
        }
    }
    None
}

fn cursor_main_transcript_file(session_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if !discovery_metadata_directory_exists(session_dir) {
        return None;
    }
    let preferred = session_dir.join(format!("{session_id}.jsonl"));
    if discovery_metadata_file_exists(&preferred) {
        return Some(preferred);
    }
    let mut files = fs::read_dir(session_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            discovery_metadata_file_exists(path)
                && path
                    .extension()
                    .and_then(|value| value.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("jsonl"))
                    .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    files.sort();
    files.into_iter().next()
}

fn cursor_session_display_name(project_label: &str, session_id: &str) -> String {
    let short_id = session_id.chars().take(8).collect::<String>();
    format!("{project_label} · {short_id}")
}

fn cursor_store_label(name: &str) -> String {
    if name.eq_ignore_ascii_case("empty-window") {
        return "Cursor empty window".to_string();
    }
    let label =
        if name.len() > 2 && name.as_bytes()[0].is_ascii_alphabetic() && name.as_bytes()[1] == b'-'
        {
            &name[2..]
        } else {
            name
        };
    let label = label.replace('-', " ");
    if label.trim().is_empty() {
        "Cursor conversation".to_string()
    } else {
        label.trim().to_string()
    }
}

fn is_hermes_sessions_file(source_file: &Path, source_kind: &str) -> bool {
    source_kind.contains("hermes")
        && source_file
            .file_name()
            .and_then(|value| value.to_str())
            .map(|name| name.eq_ignore_ascii_case("sessions.json"))
            .unwrap_or(false)
}

fn is_openclaw_sessions_file(source_file: &Path, source_kind: &str) -> bool {
    source_kind.contains("openclaw")
        && source_file
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.eq_ignore_ascii_case("sessions.json"))
            .unwrap_or(false)
        && path_components_lower(source_file)
            .iter()
            .any(|component| component == ".openclaw")
}

/// OpenClaw releases before the database-first store keep one `sessions.json`
/// per agent and sibling `<session-id>.jsonl` transcripts. Preserve those
/// conversations while preferring the transcript file over the index payload.
fn scan_openclaw_sessions_file(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    let Some(text) = read_raw_text_file(source_file, SOURCE_TEXT_METADATA_MAX_BYTES) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let Some(entries) = value.as_object() else {
        return;
    };
    let session_source = DiscoverySource {
        kind: "openclaw_legacy_sessions".to_string(),
        label: source.label.clone(),
        path: source.path.clone(),
        detail: source.detail.clone(),
        mode: SourceMode::TextMetadata,
    };
    for (session_key, entry) in entries {
        let entry_text = entry.to_string();
        let linked_paths = extract_session_cwd(&entry_text)
            .filter(|path| is_session_project_link_path(path, false))
            .into_iter()
            .collect::<Vec<_>>();
        for path in &linked_paths {
            add_candidate(
                candidates,
                path,
                &session_source,
                "session_path",
                "OpenClaw conversation working directory",
                Some(display_path(source_file)),
                38,
            );
            add_marker_signals(candidates, path);
            add_activity_signal(candidates, path, source_file, "session_recent_activity");
        }
        let session_id = entry
            .get("sessionId")
            .or_else(|| entry.get("session_id"))
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty());
        let transcript = session_id
            .map(|id| source_file.with_file_name(format!("{id}.jsonl")))
            .filter(|path| discovery_metadata_file_exists(path));
        let display_name = entry
            .get("displayName")
            .or_else(|| entry.get("display_name"))
            .or_else(|| entry.get("label"))
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| session_key.to_string());
        if let Some(transcript) = transcript {
            add_session_candidate_with_display(
                sessions,
                &transcript,
                &session_source,
                &linked_paths,
                Some(display_name),
                None,
            );
        } else {
            add_session_candidate_with_display(
                sessions,
                source_file,
                &session_source,
                &linked_paths,
                Some(display_name),
                Some(session_key),
            );
        }
    }
}

fn scan_hermes_sessions_file(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    let Some(text) = read_raw_text_file(source_file, SOURCE_TEXT_METADATA_MAX_BYTES) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let Some(object) = value.as_object() else {
        return;
    };
    for (session_key, session_value) in object {
        let session_text = session_value.to_string();
        let paths = if let Some(cwd) = extract_session_cwd(&session_text)
            .map(|path| session_path_for_source(source, &path))
            .filter(|path| is_session_project_link_path(path, false))
        {
            vec![cwd]
        } else {
            extract_existing_directories(&session_text)
                .into_iter()
                .filter(|path| is_session_project_link_path(path, false))
                .collect::<Vec<_>>()
        };
        for path in &paths {
            add_candidate(
                candidates,
                path,
                source,
                "session_path",
                "Referenced by local Hermes session metadata",
                Some(display_path(source_file)),
                32,
            );
            add_marker_signals(candidates, path);
            add_activity_signal(candidates, path, source_file, "session_recent_activity");
        }
        let display_name = hermes_session_display_name(session_key, session_value);
        let session_id = session_value
            .get("session_id")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(session_key);
        let suffix = format!("hermes-session={session_id}");
        add_session_candidate_with_display(
            sessions,
            source_file,
            source,
            &paths,
            Some(display_name),
            Some(&suffix),
        );
    }
}

const HERMES_STATE_SESSION_LIMIT: usize = 5_000;
const HERMES_TRANSCRIPT_MAX_MESSAGES: usize = 4_000;
pub const HERMES_TRANSCRIPT_MAX_BYTES: usize = 768 * 1024;
const OPENCODE_STATE_SESSION_LIMIT: usize = 10_000;
const OPENCODE_TRANSCRIPT_MAX_MESSAGES: usize = 4_000;
pub const OPENCODE_TRANSCRIPT_MAX_BYTES: usize = 768 * 1024;

fn progressive_transcript_item_limit(
    default_items: usize,
    default_bytes: usize,
    max_bytes: usize,
    load_full: bool,
) -> usize {
    if load_full {
        return usize::MAX;
    }
    let windows = max_bytes
        .saturating_add(default_bytes.saturating_sub(1))
        .checked_div(default_bytes.max(1))
        .unwrap_or(1)
        .max(1);
    default_items.saturating_mul(windows)
}

/// Discover every durable Hermes conversation from the canonical `state.db`.
/// The older `sessions/sessions.json` index is still supported, but it does not
/// contain the message transcript and may omit CLI/TUI sessions. Reading the DB
/// closes both gaps while staying strictly read-only.
/// A newest-first listing that stopped at its row limit: older conversations may
/// exist beyond it.
fn row_limit_cut_off(rows_read: usize, limit: usize) -> Option<CutOff> {
    (rows_read >= limit).then_some(CutOff::size(true))
}

fn scan_hermes_state_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    if !is_hermes_state_db(&source.path) {
        return None;
    }
    let Ok(conn) = open_discovery_sqlite(&source.path) else {
        return None;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, source, title, cwd, started_at, ended_at \
         FROM sessions ORDER BY COALESCE(ended_at, started_at) DESC LIMIT ?1",
    ) else {
        return None;
    };
    let Ok(rows) = stmt.query_map([HERMES_STATE_SESSION_LIMIT as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1).unwrap_or_default(),
            row.get::<_, Option<String>>(2).unwrap_or_default(),
            row.get::<_, Option<String>>(3).unwrap_or_default(),
            row.get::<_, Option<f64>>(4).unwrap_or_default(),
            row.get::<_, Option<f64>>(5).unwrap_or_default(),
        ))
    }) else {
        return None;
    };

    let mut rows_read = 0_usize;
    for row in rows.inspect(|_| rows_read += 1).flatten() {
        let (session_id, source_name, title, cwd, started_at, ended_at) = row;
        let linked_paths = cwd
            .as_deref()
            .map(PathBuf::from)
            .map(|path| session_path_for_source(source, &path))
            .filter(|path| is_session_project_link_path(path, false))
            .into_iter()
            .collect::<Vec<_>>();
        for path in &linked_paths {
            add_candidate(
                candidates,
                path,
                source,
                "session_path",
                "Hermes conversation working directory",
                Some(display_path(&source.path)),
                38,
            );
            add_marker_signals(candidates, path);
            add_activity_signal(candidates, path, &source.path, "session_recent_activity");
        }
        let display_name = title
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                source_name
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| format!("{value} · {}", short_session_id(&session_id)))
            })
            .unwrap_or_else(|| format!("Hermes · {}", short_session_id(&session_id)));
        let suffix = format!("hermes-session={session_id}");
        add_session_candidate_with_display(
            sessions,
            &source.path,
            source,
            &linked_paths,
            Some(display_name),
            Some(&suffix),
        );
        let session_path = source_file_with_fragment(&source.path, &suffix);
        if let Some(entry) = sessions.get_mut(&candidate_key(&session_path)) {
            entry.modified_ms = ended_at
                .or(started_at)
                .and_then(sqlite_time_to_epoch_ms)
                .or(entry.modified_ms);
        }
    }
    row_limit_cut_off(rows_read, HERMES_STATE_SESSION_LIMIT)
}

fn short_session_id(session_id: &str) -> String {
    session_id.chars().take(10).collect()
}

fn sqlite_time_to_epoch_ms(value: f64) -> Option<i64> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let value = if value >= 100_000_000_000.0 {
        value
    } else {
        value * 1_000.0
    };
    (value <= i64::MAX as f64).then_some(value.round() as i64)
}

fn session_path_for_source(source: &DiscoverySource, raw: &Path) -> PathBuf {
    if raw.to_string_lossy().starts_with('/') {
        let source_path = display_path(&source.path);
        if let Some(rest) = source_path
            .to_ascii_lowercase()
            .strip_prefix(r"\\wsl.localhost\")
        {
            if let Some(distro_lower) = rest.split('\\').next() {
                if let Some(distro) = source_path
                    .strip_prefix(r"\\wsl.localhost\")
                    .and_then(|value| value.split('\\').next())
                {
                    debug_assert_eq!(distro.to_ascii_lowercase(), distro_lower);
                    return translate_wsl_path(distro, raw);
                }
            }
        }
    }
    raw.to_path_buf()
}

pub fn is_hermes_state_db(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|name| name.eq_ignore_ascii_case("state.db"))
        .unwrap_or(false)
        && path_components_lower(path)
            .iter()
            .any(|component| component == ".hermes")
}

/// Render one Hermes SQLite conversation as bounded JSONL. Keeping one JSON
/// object per message lets the existing frontend transcript parser preserve
/// roles without exposing or copying the whole database.
pub fn hermes_session_transcript(
    path: &Path,
    session_id: &str,
    max_bytes: usize,
) -> Option<(String, bool)> {
    hermes_session_transcript_window(path, session_id, max_bytes, false)
}

pub fn hermes_session_transcript_window(
    path: &Path,
    session_id: &str,
    max_bytes: usize,
    load_full: bool,
) -> Option<(String, bool)> {
    if !is_hermes_state_db(path) || session_id.trim().is_empty() || max_bytes == 0 {
        return None;
    }
    let max_bytes = if load_full { usize::MAX } else { max_bytes };
    let max_messages = progressive_transcript_item_limit(
        HERMES_TRANSCRIPT_MAX_MESSAGES,
        HERMES_TRANSCRIPT_MAX_BYTES,
        max_bytes,
        load_full,
    );
    let query_limit = max_messages.saturating_add(1).min(i64::MAX as usize) as i64;
    let conn = open_discovery_sqlite(path).ok()?;
    let mut stmt = conn
        .prepare(
            "SELECT role, content, timestamp FROM messages \
             WHERE session_id = ?1 AND COALESCE(active, 1) = 1 \
             ORDER BY timestamp DESC LIMIT ?2",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![session_id, query_limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1).unwrap_or_default(),
                row.get::<_, Option<f64>>(2).unwrap_or_default(),
            ))
        })
        .ok()?;
    let mut newest_first = Vec::new();
    let mut used = 0_usize;
    let mut truncated = false;
    for (index, row) in rows.flatten().enumerate() {
        if index >= max_messages {
            truncated = true;
            break;
        }
        let (role, content, timestamp) = row;
        let line = serde_json::json!({
            "role": role,
            "content": content.unwrap_or_default(),
            "timestamp": timestamp,
        })
        .to_string();
        let line_bytes = line.len().saturating_add(1);
        if used.saturating_add(line_bytes) > max_bytes {
            truncated = true;
            break;
        }
        used = used.saturating_add(line_bytes);
        newest_first.push(line);
    }
    newest_first.reverse();
    Some((newest_first.join("\n"), truncated))
}

const OPENCLAW_SESSION_LIMIT: usize = 5_000;
const OPENCLAW_TRANSCRIPT_MAX_EVENTS: usize = 4_000;
pub const OPENCLAW_TRANSCRIPT_MAX_BYTES: usize = 768 * 1024;

/// Read the OpenClaw global DB's authoritative per-agent database registry.
/// Paths can be absolute or relative to the global state database directory.
fn openclaw_agent_database_paths(global_db: &Path) -> Vec<PathBuf> {
    if !discovery_metadata_file_exists(global_db) {
        return Vec::new();
    }
    let Ok(conn) = open_discovery_sqlite(global_db) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare("SELECT path FROM agent_databases LIMIT 256") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    let base = global_db.parent().unwrap_or_else(|| Path::new("."));
    rows.flatten()
        .map(PathBuf::from)
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                base.join(path)
            }
        })
        .filter(|path| discovery_metadata_file_exists(path))
        .map(|path| canonical_or_original(&path))
        .filter(|path| is_openclaw_agent_database(path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn is_openclaw_agent_database(path: &Path) -> bool {
    let Ok(conn) = open_discovery_sqlite(path) else {
        return false;
    };
    sqlite_has_table(&conn, "sessions") && sqlite_has_table(&conn, "transcript_events")
}

fn sqlite_has_table(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get::<_, i64>(0),
    )
    .map(|value| value != 0)
    .unwrap_or(false)
}

/// OpenCode keeps projects, sessions and message parts in one local SQLite
/// database. Discovery deliberately reads only the small project/session tables;
/// message bodies are queried solely when the user opens one particular session.
fn scan_opencode_state_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    if !discovery_metadata_file_exists(&source.path) {
        return None;
    }
    let Ok(conn) = open_discovery_sqlite(&source.path) else {
        return None;
    };
    if !sqlite_has_table(&conn, "project") || !sqlite_has_table(&conn, "session") {
        return None;
    }

    let mut project_paths = BTreeMap::<String, PathBuf>::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, worktree FROM project \
         WHERE worktree IS NOT NULL AND TRIM(worktree) <> '' LIMIT 10000",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) {
            for row in rows.flatten() {
                let (project_id, raw_path) = row;
                let path = session_path_for_source(source, Path::new(&raw_path));
                if !discovery_metadata_directory_exists(&path)
                    || !is_explicit_session_cwd_link_path(&path)
                {
                    continue;
                }
                let path = canonical_or_original(&path);
                project_paths.insert(project_id, path.clone());
                add_opencode_project_link(candidates, source, &path, "OpenCode project registry");
            }
        }
    }

    // Recent OpenCode versions keep additional directories for a project in a
    // separate table. Treat these as explicit app registry entries too, while
    // tolerating older schemas where the table does not exist.
    if sqlite_has_table(&conn, "project_directory") {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT project_id, directory FROM project_directory \
             WHERE directory IS NOT NULL AND TRIM(directory) <> '' LIMIT 10000",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            }) {
                for row in rows.flatten() {
                    let (project_id, raw_path) = row;
                    let path = session_path_for_source(source, Path::new(&raw_path));
                    if !discovery_metadata_directory_exists(&path)
                        || !is_explicit_session_cwd_link_path(&path)
                    {
                        continue;
                    }
                    let path = canonical_or_original(&path);
                    project_paths
                        .entry(project_id)
                        .or_insert_with(|| path.clone());
                    add_opencode_project_link(
                        candidates,
                        source,
                        &path,
                        "OpenCode project directory",
                    );
                }
            }
        }
    }

    let Ok(mut stmt) = conn.prepare(
        "SELECT id, project_id, directory, title, time_created, time_updated \
         FROM session ORDER BY COALESCE(time_updated, time_created) DESC LIMIT ?1",
    ) else {
        return None;
    };
    let Ok(rows) = stmt.query_map([OPENCODE_STATE_SESSION_LIMIT as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1).unwrap_or_default(),
            row.get::<_, Option<String>>(2).unwrap_or_default(),
            row.get::<_, Option<String>>(3).unwrap_or_default(),
            row.get::<_, Option<i64>>(4).unwrap_or_default(),
            row.get::<_, Option<i64>>(5).unwrap_or_default(),
        ))
    }) else {
        return None;
    };

    let mut rows_read = 0_usize;
    for row in rows.inspect(|_| rows_read += 1).flatten() {
        let (session_id, project_id, directory, title, created_at, updated_at) = row;
        let direct_path = directory
            .as_deref()
            .map(PathBuf::from)
            .map(|path| session_path_for_source(source, &path))
            .filter(|path| {
                discovery_metadata_directory_exists(path) && is_explicit_session_cwd_link_path(path)
            });
        let linked_path = direct_path.or_else(|| {
            project_id
                .as_deref()
                .and_then(|project_id| project_paths.get(project_id).cloned())
        });
        let linked_paths = linked_path.into_iter().collect::<Vec<_>>();
        for path in &linked_paths {
            add_opencode_project_link(
                candidates,
                source,
                path,
                "OpenCode conversation working directory",
            );
            add_activity_signal(candidates, path, &source.path, "session_recent_activity");
        }

        let display_name = title
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("OpenCode · {}", short_session_id(&session_id)));
        let suffix = format!("opencode-session={session_id}");
        add_session_candidate_with_display(
            sessions,
            &source.path,
            source,
            &linked_paths,
            Some(display_name),
            Some(&suffix),
        );
        let session_path = source_file_with_fragment(&source.path, &suffix);
        if let Some(entry) = sessions.get_mut(&candidate_key(&session_path)) {
            entry.modified_ms = updated_at
                .or(created_at)
                .and_then(|value| sqlite_time_to_epoch_ms(value as f64))
                .or(entry.modified_ms);
        }
    }
    row_limit_cut_off(rows_read, OPENCODE_STATE_SESSION_LIMIT)
}

fn add_opencode_project_link(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    source: &DiscoverySource,
    path: &Path,
    label: &'static str,
) {
    add_candidate(
        candidates,
        path,
        source,
        "app_project_registry",
        label,
        Some(display_path(&source.path)),
        44,
    );
    add_marker_signals(candidates, path);
}

/// Resolve one app-owned cwd/worktree into a safe local project root. Attribution
/// is metadata-only: WSL stays behind its opt-in gate, absent/non-directory paths
/// are ignored, and canonicalization happens only after the cheap existence check.
fn app_attribution_project_root(source: &DiscoverySource, raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path = session_path_for_source(source, Path::new(raw));
    if !discovery_metadata_directory_exists(&path) || !is_explicit_session_cwd_link_path(&path) {
        return None;
    }
    Some(canonical_or_original(&path))
}

/// Bounded project roots from OpenCode's SQLite store. Only the path columns of
/// `project`, optional `project_directory`, and `session` are queried; message and
/// part tables are never touched. Each query has its own hard row ceiling and the
/// database is opened read-only/no-recall by `open_discovery_sqlite`.
fn opencode_project_roots_from_store(store: &Path) -> Vec<PathBuf> {
    if !discovery_metadata_file_exists(store) {
        return Vec::new();
    }
    let Ok(conn) = open_discovery_sqlite(store) else {
        return Vec::new();
    };
    let source = DiscoverySource {
        kind: "opencode_state".to_string(),
        label: "OpenCode projects and conversations".to_string(),
        path: store.to_path_buf(),
        detail: None,
        mode: SourceMode::OpenCodeState,
    };
    let mut roots = BTreeMap::<String, PathBuf>::new();
    let mut collect = |sql: &str| {
        let Ok(mut stmt) = conn.prepare(sql) else {
            return;
        };
        let Ok(rows) = stmt.query_map([OPENCODE_ATTRIBUTION_ROW_LIMIT as i64], |row| {
            row.get::<_, String>(0)
        }) else {
            return;
        };
        for raw in rows.flatten() {
            if let Some(path) = app_attribution_project_root(&source, &raw) {
                roots.entry(candidate_key(&path)).or_insert(path);
            }
        }
    };

    if sqlite_has_table(&conn, "project") {
        collect(
            "SELECT worktree FROM project \
             WHERE worktree IS NOT NULL AND TRIM(worktree) <> '' LIMIT ?1",
        );
    }
    if sqlite_has_table(&conn, "project_directory") {
        collect(
            "SELECT directory FROM project_directory \
             WHERE directory IS NOT NULL AND TRIM(directory) <> '' LIMIT ?1",
        );
    }
    if sqlite_has_table(&conn, "session") {
        collect(
            "SELECT directory FROM session \
             WHERE directory IS NOT NULL AND TRIM(directory) <> '' LIMIT ?1",
        );
    }
    roots.into_values().collect()
}

/// Bounded cwd roots from Oh My Pi's JSONL session headers. This is intentionally
/// smaller than general discovery: only `.jsonl` files are eligible, every file is
/// read through the no-recall 64 KiB prefix reader, and the walk has independent
/// depth/directory/entry/file/time ceilings. It never opens message bodies beyond
/// that prefix and never traverses a reparse-point directory.
fn omp_project_roots_from_sessions(sessions_dir: &Path) -> Vec<PathBuf> {
    if !discovery_metadata_directory_exists(sessions_dir) {
        return Vec::new();
    }
    let source = DiscoverySource {
        kind: "omp_sessions".to_string(),
        label: "Oh My Pi conversations".to_string(),
        path: sessions_dir.to_path_buf(),
        detail: None,
        mode: SourceMode::TextMetadata,
    };
    let started = Instant::now();
    let mut queue = VecDeque::from([(sessions_dir.to_path_buf(), 0_usize)]);
    let mut visited_dirs = 0_usize;
    let mut visited_entries = 0_usize;
    let mut inspected_files = 0_usize;
    let mut roots = BTreeMap::<String, PathBuf>::new();

    'walk: while let Some((dir, depth)) = queue.pop_front() {
        if started.elapsed() >= OMP_ATTRIBUTION_BUDGET
            || visited_dirs >= OMP_ATTRIBUTION_MAX_DIRS
            || visited_entries >= OMP_ATTRIBUTION_MAX_ENTRIES
            || inspected_files >= OMP_ATTRIBUTION_MAX_FILES
        {
            break;
        }
        if !discovery_metadata_directory_exists(&dir) {
            continue;
        }
        visited_dirs += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if started.elapsed() >= OMP_ATTRIBUTION_BUDGET
                || visited_entries >= OMP_ATTRIBUTION_MAX_ENTRIES
                || inspected_files >= OMP_ATTRIBUTION_MAX_FILES
            {
                break 'walk;
            }
            visited_entries += 1;
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if depth < OMP_ATTRIBUTION_MAX_DEPTH && is_traversable_dir(&path) {
                    queue.push_back((path, depth + 1));
                }
                continue;
            }
            if !file_type.is_file()
                || !path
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.eq_ignore_ascii_case("jsonl"))
            {
                continue;
            }
            inspected_files += 1;
            let Some(text) = read_text_prefix(&path, SOURCE_FILE_BYTES) else {
                continue;
            };
            let Some(cwd) = extract_session_cwd(&text) else {
                continue;
            };
            if let Some(root) = app_attribution_project_root(&source, &cwd.to_string_lossy()) {
                roots.entry(candidate_key(&root)).or_insert(root);
            }
        }
    }
    roots.into_values().collect()
}

pub fn is_opencode_state_db(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("opencode.db"))
        && open_discovery_sqlite(path).is_ok_and(|conn| {
            sqlite_has_table(&conn, "session")
                && sqlite_has_table(&conn, "message")
                && sqlite_has_table(&conn, "part")
        })
}

/// Render one OpenCode conversation as bounded JSONL. The query selects only
/// text parts belonging to the requested session and ignores reasoning/tool
/// records, keeping discovery and preview read-only and narrowly scoped.
pub fn opencode_session_transcript_window(
    path: &Path,
    session_id: &str,
    max_bytes: usize,
    load_full: bool,
) -> Option<(String, bool)> {
    if !is_opencode_state_db(path) || session_id.trim().is_empty() || max_bytes == 0 {
        return None;
    }
    let max_bytes = if load_full { usize::MAX } else { max_bytes };
    let max_messages = progressive_transcript_item_limit(
        OPENCODE_TRANSCRIPT_MAX_MESSAGES,
        OPENCODE_TRANSCRIPT_MAX_BYTES,
        max_bytes,
        load_full,
    );
    let query_limit = max_messages.saturating_add(1).min(i64::MAX as usize) as i64;
    let conn = open_discovery_sqlite(path).ok()?;
    let mut stmt = conn
        .prepare(
            "WITH recent_messages AS (\
                 SELECT id, data, time_created FROM message \
                 WHERE session_id = ?1 ORDER BY time_created DESC LIMIT ?2\
             ) \
             SELECT rm.id, rm.data, p.data \
             FROM recent_messages rm \
             LEFT JOIN part p ON p.message_id = rm.id \
             ORDER BY rm.time_created ASC, p.time_created ASC, p.id ASC",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![session_id, query_limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2).unwrap_or_default(),
            ))
        })
        .ok()?;

    #[derive(Default)]
    struct TranscriptMessage {
        id: String,
        role: String,
        timestamp: Option<i64>,
        text_parts: Vec<String>,
    }

    let mut messages = Vec::<TranscriptMessage>::new();
    for row in rows.flatten() {
        let (message_id, message_json, part_json) = row;
        if messages.last().map(|message| message.id.as_str()) != Some(message_id.as_str()) {
            let value = serde_json::from_str::<serde_json::Value>(&message_json).ok()?;
            let role = value
                .get("role")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("assistant")
                .to_string();
            let timestamp = value
                .get("time")
                .and_then(|time| time.get("created"))
                .and_then(serde_json::Value::as_i64);
            messages.push(TranscriptMessage {
                id: message_id.clone(),
                role,
                timestamp,
                text_parts: Vec::new(),
            });
        }
        let Some(part_json) = part_json else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&part_json) else {
            continue;
        };
        if value.get("type").and_then(serde_json::Value::as_str) != Some("text") {
            continue;
        }
        if let Some(text) = value
            .get("text")
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.trim().is_empty())
        {
            if let Some(message) = messages.last_mut() {
                message.text_parts.push(text.to_string());
            }
        }
    }

    let mut truncated = messages.len() > max_messages;
    if truncated {
        let remove_count = messages.len().saturating_sub(max_messages);
        messages.drain(..remove_count);
    }
    let mut newest_first = Vec::new();
    let mut used = 0_usize;
    for message in messages.into_iter().rev() {
        let content = message.text_parts.join("\n\n");
        if content.trim().is_empty() {
            continue;
        }
        let line = serde_json::json!({
            "role": message.role,
            "content": content,
            "timestamp": message.timestamp,
        })
        .to_string();
        let line_bytes = line.len().saturating_add(1);
        if used.saturating_add(line_bytes) > max_bytes {
            truncated = true;
            break;
        }
        used = used.saturating_add(line_bytes);
        newest_first.push(line);
    }
    newest_first.reverse();
    Some((newest_first.join("\n"), truncated))
}

fn scan_openclaw_state_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    if !discovery_metadata_file_exists(&source.path) {
        return None;
    }
    let mut cut_off = scan_openclaw_replay_sessions(&source.path, source, candidates, sessions);
    for agent_db in openclaw_agent_database_paths(&source.path) {
        cut_off = scan_openclaw_agent_sessions(&agent_db, source, candidates, sessions).or(cut_off);
    }
    cut_off
}

fn scan_openclaw_replay_sessions(
    global_db: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    let Ok(conn) = open_discovery_sqlite(global_db) else {
        return None;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT session_id, session_key, cwd, created_at, updated_at \
         FROM acp_replay_sessions ORDER BY updated_at DESC LIMIT ?1",
    ) else {
        return None;
    };
    let Ok(rows) = stmt.query_map([OPENCLAW_SESSION_LIMIT as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2).unwrap_or_default(),
            row.get::<_, Option<i64>>(3).unwrap_or_default(),
            row.get::<_, Option<i64>>(4).unwrap_or_default(),
        ))
    }) else {
        return None;
    };
    let mut rows_read = 0_usize;
    for row in rows.inspect(|_| rows_read += 1).flatten() {
        let (session_id, session_key, cwd, created_at, updated_at) = row;
        let linked_paths = cwd
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| is_session_project_link_path(path, false))
            .into_iter()
            .collect::<Vec<_>>();
        add_openclaw_project_links(candidates, source, global_db, &linked_paths);
        let suffix = format!("openclaw-replay={session_id}");
        add_session_candidate_with_display(
            sessions,
            global_db,
            source,
            &linked_paths,
            Some(format!(
                "{} · {}",
                session_key,
                short_session_id(&session_id)
            )),
            Some(&suffix),
        );
        let session_path = source_file_with_fragment(global_db, &suffix);
        if let Some(entry) = sessions.get_mut(&candidate_key(&session_path)) {
            entry.modified_ms = updated_at.or(created_at).or(entry.modified_ms);
        }
    }
    row_limit_cut_off(rows_read, OPENCLAW_SESSION_LIMIT)
}

fn scan_openclaw_agent_sessions(
    agent_db: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    let Ok(conn) = open_discovery_sqlite(agent_db) else {
        return None;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT s.session_id, s.session_key, s.display_name, s.updated_at, e.entry_json \
         FROM sessions s LEFT JOIN session_entries e ON e.session_id = s.session_id \
         ORDER BY s.updated_at DESC LIMIT ?1",
    ) else {
        return None;
    };
    let Ok(rows) = stmt.query_map([OPENCLAW_SESSION_LIMIT as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1).unwrap_or_default(),
            row.get::<_, Option<String>>(2).unwrap_or_default(),
            row.get::<_, Option<i64>>(3).unwrap_or_default(),
            row.get::<_, Option<String>>(4).unwrap_or_default(),
        ))
    }) else {
        return None;
    };
    let mut rows_read = 0_usize;
    for row in rows.inspect(|_| rows_read += 1).flatten() {
        let (session_id, session_key, display_name, updated_at, entry_json) = row;
        let linked_paths = entry_json
            .as_deref()
            .and_then(extract_structured_session_path)
            .filter(|path| is_session_project_link_path(path, false))
            .into_iter()
            .collect::<Vec<_>>();
        add_openclaw_project_links(candidates, source, agent_db, &linked_paths);
        let label = display_name
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .or(session_key
                .as_deref()
                .filter(|value| !value.trim().is_empty()))
            .map(str::to_string)
            .unwrap_or_else(|| format!("OpenClaw · {}", short_session_id(&session_id)));
        let suffix = format!("openclaw-session={session_id}");
        add_session_candidate_with_display(
            sessions,
            agent_db,
            source,
            &linked_paths,
            Some(label),
            Some(&suffix),
        );
        let session_path = source_file_with_fragment(agent_db, &suffix);
        if let Some(entry) = sessions.get_mut(&candidate_key(&session_path)) {
            entry.modified_ms = updated_at.or(entry.modified_ms);
        }
    }
    row_limit_cut_off(rows_read, OPENCLAW_SESSION_LIMIT)
}

fn add_openclaw_project_links(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    source: &DiscoverySource,
    source_db: &Path,
    linked_paths: &[PathBuf],
) {
    for path in linked_paths {
        add_candidate(
            candidates,
            path,
            source,
            "session_path",
            "OpenClaw conversation working directory",
            Some(display_path(source_db)),
            38,
        );
        add_marker_signals(candidates, path);
        add_activity_signal(candidates, path, source_db, "session_recent_activity");
    }
}

fn extract_structured_session_path(text: &str) -> Option<PathBuf> {
    let value = serde_json::from_str::<serde_json::Value>(text).ok()?;
    find_structured_path_value(&value, 0).map(PathBuf::from)
}

fn find_structured_path_value(value: &serde_json::Value, depth: usize) -> Option<String> {
    if depth > 6 {
        return None;
    }
    match value {
        serde_json::Value::Object(object) => {
            for key in [
                "cwd",
                "workspaceDir",
                "workspace_dir",
                "projectPath",
                "project_path",
            ] {
                if let Some(path) = object
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|path| !path.trim().is_empty())
                {
                    return Some(path.to_string());
                }
            }
            object
                .values()
                .find_map(|value| find_structured_path_value(value, depth + 1))
        }
        serde_json::Value::Array(values) => values
            .iter()
            .find_map(|value| find_structured_path_value(value, depth + 1)),
        _ => None,
    }
}

/// Read a single OpenClaw SQLite transcript selected by the synthetic fragment
/// emitted during discovery. The database remains read-only and only bounded
/// JSON event rows are returned.
pub fn openclaw_session_transcript(
    path: &Path,
    fragment: &str,
    max_bytes: usize,
) -> Option<(String, bool)> {
    openclaw_session_transcript_window(path, fragment, max_bytes, false)
}

pub fn openclaw_session_transcript_window(
    path: &Path,
    fragment: &str,
    max_bytes: usize,
    load_full: bool,
) -> Option<(String, bool)> {
    if max_bytes == 0 {
        return None;
    }
    let max_bytes = if load_full { usize::MAX } else { max_bytes };
    let max_events = progressive_transcript_item_limit(
        OPENCLAW_TRANSCRIPT_MAX_EVENTS,
        OPENCLAW_TRANSCRIPT_MAX_BYTES,
        max_bytes,
        load_full,
    );
    let query_limit = max_events.saturating_add(1).min(i64::MAX as usize) as i64;
    let conn = open_discovery_sqlite(path).ok()?;
    let (session_id, sql) = if let Some(session_id) = fragment.strip_prefix("openclaw-session=") {
        (
            session_id,
            "SELECT event_json FROM transcript_events WHERE session_id = ?1 ORDER BY seq DESC LIMIT ?2",
        )
    } else {
        let session_id = fragment.strip_prefix("openclaw-replay=")?;
        (
            session_id,
            "SELECT update_json FROM acp_replay_events WHERE session_id = ?1 ORDER BY seq DESC LIMIT ?2",
        )
    };
    if session_id.trim().is_empty() {
        return None;
    }
    let mut stmt = conn.prepare(sql).ok()?;
    let rows = stmt
        .query_map(rusqlite::params![session_id, query_limit], |row| {
            row.get::<_, String>(0)
        })
        .ok()?;
    let mut newest_first = Vec::new();
    let mut used = 0_usize;
    let mut truncated = false;
    for (index, row) in rows.flatten().enumerate() {
        if index >= max_events {
            truncated = true;
            break;
        }
        let line_bytes = row.len().saturating_add(1);
        if used.saturating_add(line_bytes) > max_bytes {
            truncated = true;
            break;
        }
        used = used.saturating_add(line_bytes);
        newest_first.push(row);
    }
    newest_first.reverse();
    Some((newest_first.join("\n"), truncated))
}

fn read_raw_text_file(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = discovery_open_file_no_recall(path).ok()?;
    let metadata = file.metadata().ok()?;
    if metadata.len() > max_bytes {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).to_string())
}

fn hermes_session_display_name(session_key: &str, value: &serde_json::Value) -> String {
    let display = value
        .get("display_name")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(session_key);
    let platform = value
        .get("platform")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            value
                .get("origin")
                .and_then(|origin| origin.get("platform"))
                .and_then(serde_json::Value::as_str)
        });
    let session_id = value
        .get("session_id")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty());
    match (platform, session_id) {
        (Some(platform), Some(session_id)) => format!("{display} · {platform} · {session_id}"),
        (Some(platform), None) => format!("{display} · {platform}"),
        (None, Some(session_id)) => format!("{display} · {session_id}"),
        (None, None) => display.to_string(),
    }
}

fn scan_sqlite_metadata_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    if !discovery_metadata_file_exists(&source.path) {
        return;
    }
    scan_sqlite_metadata_file(&source.path, source, candidates, sessions);
}

/// Open a discovery database without ever taking a write lock. SQLite WAL locks
/// created inside WSL are not interoperable with Windows UNC locking, so those
/// paths use an immutable URI snapshot. This reads the last checkpointed main DB
/// and avoids multi-second UI stalls; ordinary Windows paths keep normal
/// read-only/WAL semantics and therefore see the latest committed rows.
struct DiscoveryConnection {
    connection: Connection,
    // Holding no-recall read handles prevents a cloud provider from dehydrating
    // the main database or an existing SQLite sidecar while rusqlite is reading.
    _local_guards: Vec<fs::File>,
}

impl Deref for DiscoveryConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.connection
    }
}

fn sqlite_sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn open_discovery_sqlite(path: &Path) -> rusqlite::Result<DiscoveryConnection> {
    let mut local_guards = Vec::new();
    local_guards.push(
        discovery_open_file_no_recall(path)
            .map_err(|_| rusqlite::Error::InvalidPath(path.to_path_buf()))?,
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = sqlite_sidecar_path(path, suffix);
        if discovery_metadata_entry_exists(&sidecar) {
            local_guards.push(
                discovery_open_file_no_recall(&sidecar)
                    .map_err(|_| rusqlite::Error::InvalidPath(sidecar.clone()))?,
            );
        }
    }

    let mut flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let display = display_path(path);
    let connection = if display
        .to_ascii_lowercase()
        .starts_with(r"\\wsl.localhost\")
    {
        flags |= OpenFlags::SQLITE_OPEN_URI;
        let uri = format!("file:{display}?immutable=1");
        Connection::open_with_flags(uri, flags)
    } else {
        Connection::open_with_flags(path, flags)
    }?;
    Ok(DiscoveryConnection {
        connection,
        _local_guards: local_guards,
    })
}

fn scan_sqlite_metadata_file(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    if !discovery_metadata_file_exists(source_file) {
        return;
    }
    // Codex thread state: prefer the schema-aware `threads` reader. It retitles
    // rollouts (119/119 titled vs ~57% from session_index.jsonl) and, uniquely,
    // links each rollout's authoritative `cwd` — WITHOUT the generic scan's
    // text-mining of message columns (`first_user_message`/`preview`), which
    // scrapes stray path fragments the cwd-only policy forbids. The live DB may be
    // a sibling copy, so resolve it by newest-mtime glob first. If the schema
    // probe fails (older Codex without `threads`), fall through to the generic
    // scan so those versions still surface something.
    if source.kind == "codex_state" {
        if let Some(db_path) = codex_state_db_path(source_file) {
            if let Some(index) = read_codex_threads_index(&db_path) {
                apply_codex_state_threads(&db_path, &index, candidates, sessions);
                return;
            }
        }
    }
    if fs::symlink_metadata(source_file)
        .map(|metadata| metadata.len() > SQLITE_METADATA_MAX_BYTES)
        .unwrap_or(true)
    {
        return;
    }
    // Route through open_discovery_sqlite: identical read-only/no-mutex flags for
    // ordinary paths, but a WSL codex_state that fell through the threads reader
    // (older schema) still gets the `immutable=1` snapshot instead of a raw UNC
    // open that could take an interop-hostile WAL lock.
    let Ok(conn) = open_discovery_sqlite(source_file) else {
        return;
    };
    let Ok(mut table_stmt) = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 32",
    ) else {
        return;
    };
    let Ok(table_rows) = table_stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return;
    };
    for table in table_rows.flatten() {
        let columns = sqlite_text_columns(&conn, &table);
        for column in columns {
            let sql = format!(
                "SELECT {column} FROM {table} WHERE {column} LIKE '%C:%' OR {column} LIKE '%file:%' OR {column} LIKE '%/mnt/%' LIMIT {limit}",
                column = quote_ident(&column),
                table = quote_ident(&table),
                limit = SQLITE_TEXT_ROWS_PER_COLUMN
            );
            let Ok(mut stmt) = conn.prepare(&sql) else {
                continue;
            };
            let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
                continue;
            };
            for value in rows.flatten() {
                let paths = extract_existing_directories(&value)
                    .into_iter()
                    .filter(|path| is_session_project_link_path(path, false))
                    .collect::<Vec<_>>();
                if should_list_session_file(source_file, &source.kind) {
                    add_session_candidate(sessions, source_file, source, &paths);
                }
                for path in paths {
                    add_candidate(
                        candidates,
                        &path,
                        source,
                        "sqlite_path",
                        "Referenced by local SQLite metadata",
                        Some(format!(
                            "{}:{}:{}",
                            display_path(source_file),
                            table,
                            column
                        )),
                        36,
                    );
                    add_marker_signals(candidates, &path);
                }
            }
        }
    }
}

// --- Cursor in-IDE (Composer/agent) conversation support -----------------------
//
// Cursor keeps its in-IDE Composer/agent chats in the global
// `globalStorage/state.vscdb`. On a real machine that DB is ~344 MB — almost all of
// it is per-message content blobs in `cursorDiskKV` (~41k `agentKv:blob:<sha256>`
// rows, individually JSON message bubbles or protobuf tool records that carry NO
// conversation id in their key) — so the size-capped generic SQLite reader skips
// the whole file and these conversations never surface. The `~/.cursor/projects`
// CLI transcripts are a DIFFERENT surface and do not include these.
//
// The legacy conversation LIST lives in one `ItemTable` row,
// `composer.composerHeaders`, as JSON `{ "allComposers": [ {composerId, name?,
// subtitle?, createdAt, lastUpdatedAt?, workspaceIdentifier{ id, uri? { fsPath,
// path, external, ... } }, isArchived, ... }, ... ] }` (verified: 32 composers,
// 20 named, 17 with a resolvable workspace). Two sibling `ItemTable` rows link the
// rest to a folder: `glass.localAgentProjectMembership.v1` maps a conversation UUID
// to a project id, and `glass.localAgentProjects.v1` gives that project's
// `workspace.uri.fsPath`. Current Cursor instead stores JSON headers in the
// composerHeaders table. The shared reader prefers that table with row and byte
// bounds, retaining the legacy key when the table is absent. Listing never reads
// conversation content blobs.
//
// Every step is defensive: a missing DB/row/schema, non-JSON, or a value shift
// yields zero sessions (never a panic, never a partial-scan abort). The store is
// proprietary and may change, so a no-op is the correct failure mode.

/// One Cursor in-IDE conversation's minimal, listable metadata. Deliberately holds
/// only what a session row needs — never message text — so no conversation content
/// is ever pulled out of the DB.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CursorIdeConversation {
    /// `composerId`: the stable conversation id, used for the visible-identity key.
    id: String,
    /// Human title (`name`, falling back to `subtitle`) when the conversation has
    /// one; `None` for untitled drafts.
    title: Option<String>,
    /// The recorded workspace directory, if one resolved (self `workspaceIdentifier`
    /// first, then the project this conversation belongs to). `None` = loose.
    cwd: Option<PathBuf>,
}

/// Read one small JSON `ItemTable` value by exact key. The column is declared BLOB;
/// today Cursor writes the JSON as SQLite `text`, but a future version could store it
/// as a `blob`. Fetch whichever the cell actually holds via `get_ref` (a typed
/// `get::<String>` errors on a Blob cell and `get::<Vec<u8>>` errors on a Text cell —
/// either would silently drop every conversation on the other storage type), then
/// parse the bytes. `None` on any miss/parse failure.
fn cursor_item_json(conn: &Connection, key: &str) -> Option<serde_json::Value> {
    let mut stmt = conn
        .prepare("SELECT value FROM ItemTable WHERE key = ?1")
        .ok()?;
    let raw: Vec<u8> = stmt
        .query_row([key], |row| {
            Ok(match row.get_ref(0)? {
                rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                    bytes.to_vec()
                }
                _ => Vec::new(),
            })
        })
        .ok()?;
    serde_json::from_slice(&raw).ok()
}

/// Current Cursor stores one JSON header per row. Prefer that table when it
/// exists, even when empty, so stale legacy metadata cannot resurrect old chats.
/// Read metadata only; malformed/oversized rows never become conversations.
fn cursor_composer_headers(conn: &Connection) -> Option<serde_json::Value> {
    cursor_composer_header_list(conn).map(|(headers, _)| headers)
}

/// Most Cursor in-IDE conversations listed from one `composerHeaders` table.
const CURSOR_COMPOSER_HEADER_LIMIT: usize = 10_000;

/// The composer headers, and whether the newest-first listing stopped at its row
/// or byte limit, so older conversations may exist beyond it.
fn cursor_composer_header_list(conn: &Connection) -> Option<(serde_json::Value, bool)> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='composerHeaders')",
            [],
            |row| row.get(0),
        )
        .ok()?;
    if !has_table {
        return cursor_item_json(conn, "composer.composerHeaders").map(|headers| (headers, false));
    }
    let mut stmt = conn
        .prepare(
            "SELECT composerId, value FROM composerHeaders \
             WHERE length(CAST(value AS BLOB)) <= 262144 \
             ORDER BY lastUpdatedAt DESC, composerId LIMIT ?1",
        )
        .ok()?;
    let rows = stmt
        .query_map([CURSOR_COMPOSER_HEADER_LIMIT as i64], |row| {
            let id: String = row.get(0)?;
            let bytes = match row.get_ref(1)? {
                rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                    bytes.to_vec()
                }
                _ => Vec::new(),
            };
            Ok((id, bytes))
        })
        .ok()?;
    let mut headers = Vec::new();
    let mut seen = BTreeSet::new();
    let mut total_bytes = 0usize;
    let mut rows_read = 0_usize;
    let mut stopped_at_byte_limit = false;
    for (id, bytes) in rows.inspect(|_| rows_read += 1).flatten() {
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > REGISTRY_MAX_BYTES as usize {
            stopped_at_byte_limit = true;
            break;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if id.trim().is_empty()
            || value.get("composerId").and_then(|value| value.as_str()) != Some(id.as_str())
            || !seen.insert(id)
        {
            continue;
        }
        headers.push(value);
    }
    Some((
        serde_json::json!({ "allComposers": headers }),
        stopped_at_byte_limit || rows_read >= CURSOR_COMPOSER_HEADER_LIMIT,
    ))
}

/// Decode a VS Code `Uri`-shaped JSON object to the Windows directory it names.
/// Prefers `fsPath` (already native), then `path` (posix `/c:/...`), then `external`
/// (a `file://` URI). Existence is the caller's gate — a recorded-but-deleted folder
/// still decodes so the conversation can be reported loose rather than dropped.
fn cursor_uri_to_path(uri: &serde_json::Value) -> Option<PathBuf> {
    if let Some(fs_path) = uri.get("fsPath").and_then(|value| value.as_str()) {
        if fs_path.len() > 1 && fs_path.as_bytes()[1] == b':' {
            return Some(PathBuf::from(fs_path));
        }
    }
    if let Some(path) = uri.get("path").and_then(|value| value.as_str()) {
        let trimmed = path.trim_start_matches('/');
        if trimmed.len() > 1 && trimmed.as_bytes()[1] == b':' {
            return Some(PathBuf::from(trimmed.replace('/', "\\")));
        }
    }
    // `external` is a percent-encoded `file://` URI; reuse the Antigravity decoder,
    // which already handles `file:///c%3A/...` -> `C:\...`.
    uri.get("external")
        .and_then(|value| value.as_str())
        .and_then(antigravity_folder_uri_to_path)
}

/// Build the `projectId -> workspace directory` map from `glass.localAgentProjects.v1`
/// (each entry `{ id, workspace: { uri? } }`). Empty when the row is absent/misshaped;
/// only entries whose workspace URI decodes are kept.
fn cursor_project_paths(conn: &Connection) -> BTreeMap<String, PathBuf> {
    let mut map = BTreeMap::new();
    let Some(projects) = cursor_item_json(conn, "glass.localAgentProjects.v1") else {
        return map;
    };
    let Some(list) = projects.as_array() else {
        return map;
    };
    for project in list {
        let Some(id) = project.get("id").and_then(|value| value.as_str()) else {
            continue;
        };
        if let Some(path) = project
            .get("workspace")
            .and_then(|workspace| workspace.get("uri"))
            .and_then(cursor_uri_to_path)
        {
            map.insert(id.to_string(), path);
        }
    }
    map
}

/// Extract the listable conversations from a Cursor `composer.composerHeaders` value
/// plus the two project-linking rows, as pure JSON work so it is unit-testable
/// without SQLite. Each composer becomes one [`CursorIdeConversation`]; its `cwd` is
/// the self `workspaceIdentifier.uri` when present and existing, else the folder of
/// the project it belongs to (via `membership` + `project_paths`). A recorded folder
/// that no longer exists resolves to loose (`cwd = None`) rather than a dead link.
fn cursor_ide_conversations_from_json(
    headers: &serde_json::Value,
    membership: &serde_json::Value,
    project_paths: &BTreeMap<String, PathBuf>,
) -> Vec<CursorIdeConversation> {
    let Some(composers) = headers
        .get("allComposers")
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    let membership = membership.as_object();
    let mut out = Vec::new();
    for composer in composers {
        let Some(id) = composer.get("composerId").and_then(|value| value.as_str()) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        // Title: `name` first, then `subtitle`; blanks are treated as untitled.
        let title = ["name", "subtitle"]
            .iter()
            .find_map(|field| composer.get(*field).and_then(|value| value.as_str()))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        // cwd: the conversation's own workspace URI wins when it exists on disk.
        let mut cwd = composer
            .get("workspaceIdentifier")
            .and_then(|workspace| workspace.get("uri"))
            .and_then(cursor_uri_to_path)
            .filter(|path| discovery_metadata_directory_exists(path));
        // Otherwise fall back to the project this conversation is a member of.
        if cwd.is_none() {
            if let Some(project_id) = membership
                .and_then(|map| map.get(id))
                .and_then(|value| value.as_str())
            {
                cwd = project_paths
                    .get(project_id)
                    .filter(|path| discovery_metadata_directory_exists(path))
                    .cloned();
            }
        }
        out.push(CursorIdeConversation {
            id: id.to_string(),
            title,
            cwd,
        });
    }
    out
}

/// List Cursor's in-IDE Composer/agent conversations as sessions, linking each to its
/// recorded workspace directory (loose when none resolves). Opens the DB read-only
/// and reads only the three small metadata rows; any failure is a clean no-op.
fn scan_cursor_ide_chats_source(
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) -> Option<CutOff> {
    if !discovery_metadata_file_exists(&source.path) {
        return None;
    }
    // Read-only, no write lock. This is the same open policy the other Cursor SQLite
    // readers use; a live Cursor may hold a WAL, which read-only open tolerates.
    let Ok(conn) = open_discovery_sqlite(&source.path) else {
        return None;
    };
    let Some((headers, stopped_at_limit)) = cursor_composer_header_list(&conn) else {
        // No composer headers -> nothing to list (older Cursor, or schema shift).
        return None;
    };
    let membership = cursor_item_json(&conn, "glass.localAgentProjectMembership.v1")
        .unwrap_or(serde_json::Value::Null);
    let project_paths = cursor_project_paths(&conn);
    for conversation in cursor_ide_conversations_from_json(&headers, &membership, &project_paths) {
        add_cursor_ide_conversation_session(sessions, candidates, source, &conversation);
    }
    stopped_at_limit.then_some(CutOff::size(true))
}

/// Register one Cursor in-IDE conversation as a session (and, when it has a
/// workspace, wire up the project candidate/markers/recency like other cwd-linked
/// sessions). The visible-identity key is derived from the `composerId` via a
/// `cursor-ide-chat=<id>` path fragment, so re-discovery folds duplicates while
/// distinct conversations never collapse.
fn add_cursor_ide_conversation_session(
    sessions: &mut BTreeMap<String, SessionBuilder>,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    source: &DiscoverySource,
    conversation: &CursorIdeConversation,
) {
    let linked: Vec<PathBuf> = conversation
        .cwd
        .as_ref()
        .filter(|path| !is_agent_scratch_path(path) && discovery_metadata_directory_exists(path))
        .cloned()
        .into_iter()
        .collect();
    // Untitled drafts still list with a stable synthetic name so the row is not blank
    // and distinct drafts stay visually distinguishable.
    let display_name = conversation.title.clone().unwrap_or_else(|| {
        let short = conversation
            .id
            .split('-')
            .next()
            .unwrap_or(&conversation.id);
        format!("Cursor chat {short}")
    });
    add_session_candidate_with_display(
        sessions,
        &source.path,
        source,
        &linked,
        Some(display_name),
        Some(&format!("cursor-ide-chat={}", conversation.id)),
    );
    for path in &linked {
        add_candidate(
            candidates,
            path,
            source,
            "session_path",
            "AI session working directory",
            Some(display_path(&source.path)),
            32,
        );
        add_marker_signals(candidates, path);
        add_activity_signal(candidates, path, &source.path, "session_recent_activity");
    }
}

// --- Cursor in-IDE conversation TRANSCRIPT (preview) ---------------------------
//
// Verified against a real 344 MB `state.vscdb` (read-only): the ORDER + membership
// of a composer's messages live in `cursorDiskKV` row `composerData:<composerId>`,
// whose `fullConversationHeadersOnly` is an ORDERED array of
// `{ bubbleId, type, serverBubbleId, grouping, contentHeightHint }` (type 1 = user,
// 2 = assistant). Each header resolves to its message row
// `bubbleId:<composerId>:<bubbleId>`; the readable reply text is the bubble's `text`
// field (user bubbles also carry a `richText` ProseMirror doc, but `text` is the
// clean carrier). Assistant `thinking.text` is internal reasoning, NOT the reply, so
// it is deliberately not rendered. On that machine every bubble was JSON stored as
// SQLite text; other installs may store protobuf/undecodable bubbles, so those are
// handled gracefully (readable-UTF-8 scavenge, else a short placeholder). We load
// ONLY the target composer's record + its own bubbles by exact key — never the whole
// ~20k-bubble table — so this is safe regardless of the DB's size.

/// How many of a Cursor composer's most-recent messages a preview may render, and the
/// byte ceiling for the assembled transcript. Mirrors the Hermes/OpenClaw/Antigravity
/// caps so one enormous conversation can't blow up the preview.
const CURSOR_IDE_TRANSCRIPT_MAX_MESSAGES: usize = 4_000;
pub const CURSOR_IDE_TRANSCRIPT_MAX_BYTES: usize = 768 * 1024;

/// Read one `cursorDiskKV` value by exact key, returning its raw bytes. Like
/// [`cursor_item_json`], the column is declared BLOB but today holds text, so read
/// whichever the cell actually stores via `get_ref` rather than a typed getter that
/// would error on the other storage type. `None` on any miss.
fn cursor_kv_bytes(conn: &Connection, key: &str) -> Option<Vec<u8>> {
    let mut stmt = conn
        .prepare("SELECT value FROM cursorDiskKV WHERE key = ?1")
        .ok()?;
    stmt.query_row([key], |row| {
        Ok(match row.get_ref(0)? {
            rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                bytes.to_vec()
            }
            _ => Vec::new(),
        })
    })
    .ok()
}

/// Render one bubble's raw stored bytes into a readable turn body. JSON bubbles yield
/// their `text` (falling back to a plain-string `richText`); a protobuf/undecodable
/// bubble is salvaged by the schema-less protobuf text walk, and only if THAT finds
/// nothing do we emit a short placeholder. Returns `None` for a JSON bubble that is
/// deliberately empty (a tool-call/diff bubble with no prose) so the caller can skip
/// it entirely rather than print an empty turn.
fn cursor_bubble_body(raw: &[u8]) -> Option<String> {
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(raw) {
        // Primary: the plain `text` reply. Fallback: a `richText` that happens to be a
        // bare string (older bubbles); a JSON ProseMirror `richText` is skipped here
        // because `text` already mirrors it on every bubble we observed.
        let text = value
            .get("text")
            .and_then(|value| value.as_str())
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                value
                    .get("richText")
                    .and_then(|value| value.as_str())
                    .filter(|value| !value.trim().is_empty())
            });
        return text.map(|value| value.trim_end().to_string());
    }
    // Not JSON: treat as protobuf/undecodable. Recover any plainly-readable UTF-8 via
    // the same schema-less walk the Antigravity reader uses; never emit raw bytes.
    if let Some(block) = step_text_from_fragments(extract_protobuf_text_fragments(raw)) {
        return Some(block);
    }
    Some("_[unrenderable message]_".to_string())
}

/// Assemble a readable, role-labelled transcript for one Cursor in-IDE composer from
/// the composer record JSON plus a resolver that fetches each bubble's raw bytes by
/// id. Split out as (mostly) pure logic so it is unit-testable without a live 344 MB
/// SQLite file: the SQLite entry point [`cursor_ide_chat_transcript`] just supplies a
/// closure that reads `bubbleId:<composerId>:<id>`.
///
/// Turns are emitted OLDEST-first (matching the Antigravity/Hermes previews). To
/// honor the message cap while keeping the newest turns, the TAIL of the ordered
/// header list is taken. Skipped/empty bubbles never abort the render.
fn cursor_transcript_from_composer<F>(
    composer: &serde_json::Value,
    mut bubble_bytes: F,
    max_messages: usize,
    max_bytes: usize,
) -> Option<(String, bool)>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    if max_bytes == 0 {
        return None;
    }
    let headers = composer
        .get("fullConversationHeadersOnly")
        .and_then(|value| value.as_array())?;

    // Keep only the newest `max_messages` headers (the tail), flagging truncation when
    // older turns were dropped — same "newest messages only" contract as the siblings.
    let mut truncated = headers.len() > max_messages;
    let start = headers.len().saturating_sub(max_messages);

    let mut blocks: Vec<String> = Vec::new();
    let mut total = 0usize;
    for header in &headers[start..] {
        let Some(id) = header.get("bubbleId").and_then(|value| value.as_str()) else {
            continue;
        };
        // Cursor encodes the speaker as `type`: 1 = user, 2 = assistant.
        let role = match header.get("type").and_then(serde_json::Value::as_i64) {
            Some(1) => "User",
            Some(2) => "Assistant",
            _ => "Message",
        };
        let Some(raw) = bubble_bytes(id) else {
            // The header points at a bubble row that isn't present (partial store /
            // pruned history): skip it rather than abort the whole transcript.
            continue;
        };
        let Some(body) = cursor_bubble_body(&raw) else {
            continue; // empty tool-call/diff bubble: no prose to show.
        };
        let block = format!("## {role}\n\n{body}");
        // +2 accounts for the blank-line separator between turns.
        if total + block.len() + 2 > max_bytes && !blocks.is_empty() {
            truncated = true;
            break;
        }
        total += block.len() + 2;
        blocks.push(block);
    }

    if blocks.is_empty() {
        return None;
    }
    let mut text = String::with_capacity(total + 128);
    if truncated {
        text.push_str(
            "[Showing the most recent messages of this Cursor conversation. Earlier messages are left out.]\n\n",
        );
    }
    text.push_str(&blocks.join("\n\n"));
    Some((text, truncated))
}

/// The outcome of trying to render one Cursor in-IDE conversation. Distinguishing
/// "empty" from "unavailable" lets the caller show the RIGHT note: a conversation with
/// no persisted messages read PERFECTLY — it just has nothing to show — so it must NOT
/// get the alarming "couldn't read this store, it may be in use" note, which is reserved
/// for a genuinely unreadable/locked DB. On a real machine ~1/3 of the listed composers
/// are empty drafts (plus the odd NULL record), so this distinction matters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorChatTranscript {
    /// A readable transcript plus whether older turns were dropped to fit the cap.
    Rendered { text: String, truncated: bool },
    /// The DB opened fine but this composer has no renderable messages: a 0-message
    /// draft, or a missing/NULL/unparseable `composerData` record for a listed
    /// composer (Cursor never persisted a conversation body for it).
    Empty,
    /// The DB itself could not be opened (locked mid-write, corrupt, wrong path) — the
    /// only case where the caller should surface the "close the app and retry" note.
    Unavailable,
}

/// Read-only, size-bounded transcript for one Cursor in-IDE (Composer/agent)
/// conversation identified by its `composerId`. Loads ONLY that composer's
/// `composerData:` record and the specific `bubbleId:` rows it references — never the
/// whole content-blob table. Fully defensive: no panic on a missing row, non-JSON
/// value, or schema shift. Only a failure to OPEN the DB is [`CursorChatTranscript::Unavailable`];
/// a listed composer whose record is absent/NULL/unparseable, or which simply has no
/// messages, is [`CursorChatTranscript::Empty`] (a calm "no messages" note, not an alarm).
pub fn cursor_ide_chat_transcript(
    path: &Path,
    composer_id: &str,
    max_bytes: usize,
) -> CursorChatTranscript {
    cursor_ide_chat_transcript_window(path, composer_id, max_bytes, false)
}

pub fn cursor_ide_chat_transcript_window(
    path: &Path,
    composer_id: &str,
    max_bytes: usize,
    load_full: bool,
) -> CursorChatTranscript {
    if composer_id.trim().is_empty() || max_bytes == 0 {
        return CursorChatTranscript::Unavailable;
    }
    let max_bytes = if load_full { usize::MAX } else { max_bytes };
    let max_messages = progressive_transcript_item_limit(
        CURSOR_IDE_TRANSCRIPT_MAX_MESSAGES,
        CURSOR_IDE_TRANSCRIPT_MAX_BYTES,
        max_bytes,
        load_full,
    );
    let Ok(conn) = open_discovery_sqlite(path) else {
        // The store itself is unreadable (locked/corrupt) — the one true "unavailable".
        return CursorChatTranscript::Unavailable;
    };
    // From here the DB is open, so any missing/NULL/unparseable record or empty body is
    // "this conversation has nothing to show", never the alarming unreadable-store note.
    let Some(record_bytes) = cursor_kv_bytes(&conn, &format!("composerData:{composer_id}")) else {
        return CursorChatTranscript::Empty;
    };
    let Ok(composer) = serde_json::from_slice::<serde_json::Value>(&record_bytes) else {
        return CursorChatTranscript::Empty;
    };
    match cursor_transcript_from_composer(
        &composer,
        |bubble_id| cursor_kv_bytes(&conn, &format!("bubbleId:{composer_id}:{bubble_id}")),
        max_messages,
        max_bytes,
    ) {
        Some((text, truncated)) => CursorChatTranscript::Rendered { text, truncated },
        // Record parsed but no renderable turns (0 headers, or all bubbles empty).
        None => CursorChatTranscript::Empty,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorRecordedDiffLine {
    pub kind: String,
    pub content: String,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorRecordedEdit {
    pub path: String,
    pub request: Option<String>,
    pub lines: Vec<CursorRecordedDiffLine>,
}

/// Decode Cursor's recorded `edit_file_v2` diff bubbles for one composer only.
/// The caller owns secret redaction before IPC. This reader is bounded, opens
/// the database read-only and never scans unrelated composers or file bodies.
pub fn cursor_ide_chat_changes(
    path: &Path,
    composer_id: &str,
) -> Result<Vec<CursorRecordedEdit>, String> {
    const MAX_EDITS: usize = 500;
    const MAX_LINES_PER_EDIT: usize = 800;
    const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;

    if composer_id.trim().is_empty() {
        return Err("Code Hangar needs a Cursor conversation to list its changes.".to_string());
    }
    let conn = open_discovery_sqlite(path).map_err(|error| {
        format!("Cursor's local conversation store could not be opened: {error}")
    })?;
    let record_bytes = cursor_kv_bytes(&conn, &format!("composerData:{composer_id}"))
        .ok_or_else(|| "Cursor didn't save the messages of this conversation.".to_string())?;
    let composer = serde_json::from_slice::<serde_json::Value>(&record_bytes).map_err(|_| {
        "Cursor saved this conversation in a format Code Hangar can't read yet.".to_string()
    })?;
    let headers = composer
        .get("fullConversationHeadersOnly")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            "Cursor saved this conversation without its list of messages.".to_string()
        })?;
    let start = headers
        .len()
        .saturating_sub(CURSOR_IDE_TRANSCRIPT_MAX_MESSAGES);
    let mut latest_request: Option<String> = None;
    let mut captured = 0usize;
    let mut edits = Vec::new();

    for header in &headers[start..] {
        if edits.len() >= MAX_EDITS || captured >= MAX_CAPTURE_BYTES {
            break;
        }
        let Some(bubble_id) = header.get("bubbleId").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(raw) = cursor_kv_bytes(&conn, &format!("bubbleId:{composer_id}:{bubble_id}"))
        else {
            continue;
        };
        let Ok(bubble) = serde_json::from_slice::<serde_json::Value>(&raw) else {
            continue;
        };
        if header.get("type").and_then(serde_json::Value::as_i64) == Some(1) {
            latest_request = bubble
                .get("text")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
        }
        let Some(tool) = bubble
            .get("toolFormerData")
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        if tool.get("name").and_then(serde_json::Value::as_str) != Some("edit_file_v2") {
            continue;
        }
        let params = match tool.get("params") {
            Some(serde_json::Value::String(encoded)) => {
                serde_json::from_str::<serde_json::Value>(encoded).ok()
            }
            Some(value @ serde_json::Value::Object(_)) => Some(value.clone()),
            _ => None,
        };
        let Some(path) = params
            .as_ref()
            .and_then(|value| value.get("relativeWorkspacePath"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        let Some(diff_lines) = tool
            .get("additionalData")
            .and_then(|value| value.get("precomputedDiff"))
            .and_then(|value| value.get("lines"))
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        let mut lines = Vec::new();
        for line in diff_lines.iter().take(MAX_LINES_PER_EDIT) {
            let Some(kind) = line.get("type").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let normalized = match kind.to_ascii_lowercase().as_str() {
                "added" => "added",
                "removed" => "removed",
                "unchanged" | "context" => "context",
                _ => "note",
            };
            let content = line
                .get("content")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if captured.saturating_add(content.len()) > MAX_CAPTURE_BYTES {
                break;
            }
            captured += content.len();
            lines.push(CursorRecordedDiffLine {
                kind: normalized.to_string(),
                content: content.to_string(),
                old_line: line
                    .get("originalLineNumber")
                    .and_then(serde_json::Value::as_u64),
                new_line: line
                    .get("modifiedLineNumber")
                    .and_then(serde_json::Value::as_u64),
            });
        }
        if !lines.is_empty() {
            edits.push(CursorRecordedEdit {
                path: path.to_string(),
                request: latest_request.clone(),
                lines,
            });
        }
    }
    Ok(edits)
}

/// The human title of one Cursor composer (its `name`, then `subtitle`) from the
/// small `composer.composerHeaders` row, for use as a preview display name. `None`
/// when the row/composer is absent or the composer is untitled.
pub fn cursor_ide_chat_title(path: &Path, composer_id: &str) -> Option<String> {
    if composer_id.trim().is_empty() {
        return None;
    }
    let conn = open_discovery_sqlite(path).ok()?;
    let headers = cursor_composer_headers(&conn)?;
    let composers = headers
        .get("allComposers")
        .and_then(|value| value.as_array())?;
    let composer = composers.iter().find(|composer| {
        composer.get("composerId").and_then(|v| v.as_str()) == Some(composer_id)
    })?;
    ["name", "subtitle"]
        .iter()
        .find_map(|field| composer.get(*field).and_then(|value| value.as_str()))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// List + link an Antigravity conversation `.db`. The conversation itself is the
/// session (always listed — it is the canonical Antigravity chat transcript); its
/// project links are the authoritative folder roots resolved from the Antigravity
/// summaries proto (an Antigravity project spans several roots, all read from that
/// project's OWN registry — see [`antigravity_conversation_projects`]), with a
/// per-conversation `.db` metadata-blob fallback, never scraped from the
/// conversation's step payloads (which mention many unrelated folders). Read-only
/// and fully defensive: a malformed or unreadable database is still listed as a
/// loose session, never panics.
fn scan_antigravity_conversation_db(
    source_file: &Path,
    source: &DiscoverySource,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    proto_map: &AntigravityProtoMap,
) {
    // All of the conversation's project roots (or none): an Antigravity project
    // spans several folders, so one conversation can link to each of them.
    let linked = antigravity_conversation_projects(source_file, proto_map);
    let display_name = antigravity_conversation_display_name(source_file);
    add_session_candidate_with_display(sessions, source_file, source, &linked, display_name, None);
    for path in &linked {
        add_candidate(
            candidates,
            path,
            source,
            "antigravity_conversation_path",
            "Mentioned in an Antigravity conversation",
            Some(display_path(source_file)),
            32,
        );
        add_marker_signals(candidates, path);
        add_activity_signal(candidates, path, source_file, "session_recent_activity");
    }
}

fn sqlite_text_columns(conn: &Connection, table: &str) -> Vec<String> {
    let pragma = format!("PRAGMA table_info({})", quote_ident(table));
    let Ok(mut stmt) = conn.prepare(&pragma) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        let type_name: String = row.get(2).unwrap_or_default();
        Ok((name, type_name))
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter_map(|(name, type_name)| {
            let lower = type_name.to_ascii_lowercase();
            (lower.contains("text") || lower.contains("char") || lower.is_empty()).then_some(name)
        })
        .take(24)
        .collect()
}

// --- Antigravity (Gemini IDE) conversation `.db` support ------------------------
//
// Antigravity moves a live conversation out of its frozen brain `transcript.jsonl`
// into a plain (un-encrypted) SQLite database at
// `~/.gemini/antigravity/conversations/<uuid>.db`. The chat lives in the `steps`
// table ordered by `idx`, with each message held in the `step_payload` BLOB as
// raw protobuf bytes. We never have the schema, so human text is recovered by a
// schema-less protobuf wire-format scan (see `extract_protobuf_text_fragments`).
//
// Project LINKING, however, must NOT come from the step payloads: a single
// conversation's steps mention many unrelated folders, so scraping them smears
// one chat across several projects. The authoritative one-conversation→one-PROJECT
// mapping lives in `~/.gemini/antigravity/agyhub_summaries_proto.pb` (a flat list
// of per-conversation summary records); each `.db` also carries its own folder in
// the `trajectory_metadata_blob` row `id='main'` as a fallback. A project itself
// spans several folder roots, so a conversation links to ALL of its project's
// on-disk roots — read from that project's OWN registry file, never scraped from
// step payloads — which keeps the one-conversation→one-PROJECT guarantee intact.
// See `antigravity_proto_map` / `antigravity_conversation_projects`.

/// Maximum protobuf nesting depth the text scanner will recurse into. Bounded so
/// a crafted/garbage blob can never blow the stack.
const PROTOBUF_SCAN_MAX_DEPTH: u32 = 6;
/// Shortest length-delimited UTF-8 run worth emitting as a text fragment. Skips
/// 1-character noise without dropping short words.
const PROTOBUF_MIN_TEXT_LEN: usize = 2;
/// How much of a conversation `.db` transcript to render in a preview. Antigravity
/// conversations are large (tens of MB), so the preview keeps the newest steps up
/// to this many bytes of extracted text and notes the truncation.
pub const ANTIGRAVITY_TRANSCRIPT_MAX_BYTES: usize = 768 * 1024;
/// Hard cap on how many of the newest `steps` rows a single conversation preview
/// will decode, so even a pathological row count stays bounded.
const ANTIGRAVITY_TRANSCRIPT_MAX_STEPS: usize = 4_000;
/// Discovery reads only a handful of bounded early steps to derive a human label.
const ANTIGRAVITY_TITLE_MAX_STEPS: usize = 8;
const ANTIGRAVITY_TITLE_MAX_PAYLOAD_BYTES: usize = 64 * 1024;

/// True when `path` is an Antigravity conversation database
/// (`~/.gemini/antigravity/conversations/<name>.db`). These are Windows-home only
/// stores; the caller is responsible for the home/platform gating, this only
/// checks the path shape.
pub fn is_antigravity_conversation_db(path: &Path) -> bool {
    let is_db = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("db"))
        .unwrap_or(false);
    if !is_db {
        return false;
    }
    let components = path_components_lower(path);
    // Both the main store (`antigravity/`) and the second IDE store
    // (`antigravity-ide/`) hold live conversations as `<uuid>.db`.
    component_sequence_contains(&components, &[".gemini", "antigravity", "conversations"])
        || component_sequence_contains(
            &components,
            &[".gemini", "antigravity-ide", "conversations"],
        )
}

/// Whether `path` lives in the second Antigravity IDE store (`~/.gemini/antigravity-ide`)
/// rather than the main `~/.gemini/antigravity` store. Used to pick the IDE store's own
/// summaries proto and to apply the cross-store UUID dedup only to IDE files.
fn is_antigravity_ide_path(path: &Path) -> bool {
    component_sequence_contains(
        &path_components_lower(path),
        &[".gemini", "antigravity-ide"],
    )
}

/// One Antigravity conversation is a `<uuid>.pb` (frozen) or `<uuid>.db` (live) file
/// in a store's `conversations/` directory. The dedup keys on that UUID (the file
/// stem), so return it lowercased for a conversation file, else `None`.
fn antigravity_conversation_uuid(path: &Path) -> Option<String> {
    let ext = path.extension().and_then(|value| value.to_str())?;
    if !(ext.eq_ignore_ascii_case("pb") || ext.eq_ignore_ascii_case("db")) {
        return None;
    }
    if !component_sequence_contains(&path_components_lower(path), &["conversations"]) {
        return None;
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(|stem| stem.to_ascii_lowercase())
}

/// Whether `path` is a conversation file in the second Antigravity IDE store, i.e. a
/// candidate for cross-store UUID dedup. Gated on the IDE source kind too so the
/// check never fires for the main store's own files.
fn is_antigravity_ide_conversation_file(path: &Path, kind: &str) -> bool {
    kind == "gemini_antigravity_ide_conversations"
        && is_antigravity_ide_path(path)
        && antigravity_conversation_uuid(path).is_some()
}

/// Process-wide cache of the MAIN store's conversation UUID set, invalidated when the
/// `~/.gemini/antigravity/conversations` directory's modified-time changes (a new or
/// removed conversation bumps the directory mtime). Listing the directory is cheap,
/// but the IDE scan checks every IDE conversation against it, so caching keeps the
/// dedup O(1) per file.
static ANTIGRAVITY_MAIN_UUIDS_CACHE: Mutex<Option<AntigravityMainUuidsCache>> = Mutex::new(None);

struct AntigravityMainUuidsCache {
    modified: Option<SystemTime>,
    uuids: std::sync::Arc<BTreeSet<String>>,
}

/// Path of the main store's conversations directory under a given home, if known.
/// The home is injected so the dedup can be exercised against a synthetic tree in
/// tests without mutating the process environment.
fn antigravity_main_conversations_dir_in(home: Option<&Path>) -> Option<PathBuf> {
    Some(
        home?
            .join(".gemini")
            .join("antigravity")
            .join("conversations"),
    )
}

/// List the conversation UUIDs directly present in one conversations directory
/// (`<uuid>.pb`/`<uuid>.db`). Empty when the directory is absent/unreadable.
fn antigravity_conversation_uuids_in_dir(dir: Option<&Path>) -> BTreeSet<String> {
    let mut uuids = BTreeSet::new();
    if let Some(dir) = dir.filter(|dir| discovery_metadata_directory_exists(dir)) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Some(uuid) = antigravity_conversation_uuid(&entry.path()) {
                    uuids.insert(uuid);
                }
            }
        }
    }
    uuids
}

/// The set of conversation UUIDs present in the MAIN store (`<uuid>.pb`/`<uuid>.db`
/// under `~/.gemini/antigravity/conversations`), cached for the process and keyed on
/// the directory mtime. Empty when the directory is absent/unreadable — which
/// correctly makes the dedup a no-op so no IDE conversation is ever wrongly hidden.
fn main_antigravity_conversation_uuids() -> std::sync::Arc<BTreeSet<String>> {
    let dir = antigravity_main_conversations_dir_in(home_dir().as_deref());
    let modified = dir
        .as_ref()
        .filter(|d| discovery_metadata_directory_exists(d))
        .and_then(|d| fs::symlink_metadata(d).ok())
        .and_then(|meta| meta.modified().ok());

    let mut guard = ANTIGRAVITY_MAIN_UUIDS_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(cache) = guard.as_ref() {
        if cache.modified == modified {
            return cache.uuids.clone();
        }
    }
    let uuids = std::sync::Arc::new(antigravity_conversation_uuids_in_dir(dir.as_deref()));
    *guard = Some(AntigravityMainUuidsCache {
        modified,
        uuids: uuids.clone(),
    });
    uuids
}

/// Whether an IDE-store conversation `path`'s UUID appears in `main_uuids` (the set of
/// conversations already present in the main store). Pure set-membership so the dedup
/// rule is unit-testable without touching the filesystem or the process cache.
fn antigravity_conversation_uuid_in_set(path: &Path, main_uuids: &BTreeSet<String>) -> bool {
    match antigravity_conversation_uuid(path) {
        Some(uuid) => main_uuids.contains(&uuid),
        None => false,
    }
}

/// Whether an IDE-store conversation `path` duplicates one already present in the main
/// store (same UUID). Such a conversation is the same chat reached via a second store
/// and must not be listed twice.
fn antigravity_conversation_is_in_main_store(path: &Path) -> bool {
    antigravity_conversation_uuid_in_set(path, &main_antigravity_conversation_uuids())
}

/// Decode a single base-128 varint starting at `offset`. Returns the value and
/// the offset just past it, or `None` if the buffer ends mid-varint or the value
/// overflows 64 bits (treated as corrupt, stops the scan).
fn read_protobuf_varint(bytes: &[u8], offset: usize) -> Option<(u64, usize)> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    let mut idx = offset;
    while idx < bytes.len() {
        let byte = bytes[idx];
        idx += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((result, idx));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// Whether a decoded byte run reads as human text: valid UTF-8 that is
/// overwhelmingly printable. Used to decide emit-as-text vs recurse-as-submessage.
fn looks_like_readable_text(value: &str) -> bool {
    if value.chars().count() < PROTOBUF_MIN_TEXT_LEN {
        return false;
    }
    let mut printable = 0usize;
    let mut total = 0usize;
    for ch in value.chars() {
        total += 1;
        if !ch.is_control() || matches!(ch, '\n' | '\t' | '\r') {
            printable += 1;
        }
    }
    total > 0 && (printable * 100) >= (total * 85)
}

/// A length-delimited field that is pure ASCII with no spaces and the shape of an
/// identifier (UUID, base64-ish token, hash) carries no conversational meaning.
/// Dropping these keeps the recovered transcript readable.
fn is_opaque_identifier_fragment(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_whitespace()) {
        return false;
    }
    let alnum = trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '=' | '+' | '/'));
    if !alnum {
        return false;
    }
    // Looks like an identifier only if it is long enough to plausibly be a token
    // and has no lowercase-prose feel (it is a single run of symbols/digits).
    trimmed.len() >= 8
        && trimmed
            .chars()
            .any(|ch| ch.is_ascii_digit() || ch == '-' || ch == '_')
}

/// Walk protobuf fields, appending recovered text to `out`. Returns `true` when
/// every byte parsed as a well-formed field (clean message), `false` when a
/// corrupt/ambiguous field stopped the walk early. The clean/dirty signal lets
/// the caller decide whether a length-delimited chunk is better read as a nested
/// message or as a leaf string.
fn scan_protobuf_fragments(bytes: &[u8], depth: u32, out: &mut Vec<String>) -> bool {
    if depth > PROTOBUF_SCAN_MAX_DEPTH {
        return false;
    }
    let mut idx = 0usize;
    while idx < bytes.len() {
        let Some((key, next)) = read_protobuf_varint(bytes, idx) else {
            return false;
        };
        idx = next;
        let wire_type = key & 0x7;
        match wire_type {
            0 => {
                // varint
                let Some((_, next)) = read_protobuf_varint(bytes, idx) else {
                    return false;
                };
                idx = next;
            }
            1 => {
                // 64-bit
                if idx + 8 > bytes.len() {
                    return false;
                }
                idx += 8;
            }
            5 => {
                // 32-bit
                if idx + 4 > bytes.len() {
                    return false;
                }
                idx += 4;
            }
            2 => {
                // length-delimited
                let Some((len, next)) = read_protobuf_varint(bytes, idx) else {
                    return false;
                };
                let len = len as usize;
                idx = next;
                // Overflow-safe bounds check. `len` comes from an untrusted varint
                // (up to u64::MAX), so computing `idx + len` could wrap on 64-bit
                // and slip past the guard, panicking the slice below. `idx` is
                // always <= bytes.len() here, so compare against the bytes that
                // remain instead.
                if len > bytes.len() - idx {
                    return false;
                }
                let chunk = &bytes[idx..idx + len];
                idx += len;
                // Prefer a nested message when the chunk parses cleanly to its end
                // and yields readable text — wrapper messages often look "printable"
                // as raw bytes, so a UTF-8 check alone would swallow their contents.
                let mut nested = Vec::new();
                let clean = scan_protobuf_fragments(chunk, depth + 1, &mut nested);
                if clean && !nested.is_empty() {
                    out.append(&mut nested);
                    continue;
                }
                if let Ok(text) = std::str::from_utf8(chunk) {
                    if looks_like_readable_text(text) {
                        out.push(text.to_string());
                        continue;
                    }
                }
                // Not clean and not text: keep whatever the trial recursion found.
                out.append(&mut nested);
            }
            _ => return false, // groups / unknown wire types: stop, stay defensive
        }
    }
    true
}

/// Recover human-readable text fragments from one protobuf message by a
/// schema-less wire-format walk. Length-delimited fields that decode as mostly
/// printable UTF-8 are emitted as text; everything else is recursed into as a
/// nested message (bounded depth). Never panics; a malformed blob yields whatever
/// was recovered before the corrupt point (possibly nothing).
pub fn extract_protobuf_text_fragments(payload: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let _ = scan_protobuf_fragments(payload, 0, &mut out);
    out
}

/// Clean and de-duplicate the raw fragments recovered from one step into a
/// readable block: drops tiny/opaque-identifier fragments and consecutive
/// repeats, joins with newlines. Returns `None` when nothing readable remains.
fn step_text_from_fragments(fragments: Vec<String>) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for fragment in fragments {
        let trimmed = fragment.trim();
        if trimmed.chars().count() < PROTOBUF_MIN_TEXT_LEN {
            continue;
        }
        if is_opaque_identifier_fragment(trimmed) {
            continue;
        }
        if lines.last().map(|last| last == trimmed).unwrap_or(false) {
            continue;
        }
        lines.push(trimmed.to_string());
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn antigravity_conversation_display_name(path: &Path) -> Option<String> {
    let conn = open_discovery_sqlite(path).ok()?;
    let mut stmt = conn
        .prepare("SELECT substr(step_payload, 1, ?1) FROM steps ORDER BY idx ASC LIMIT ?2")
        .ok()?;
    let rows = stmt
        .query_map(
            rusqlite::params![
                ANTIGRAVITY_TITLE_MAX_PAYLOAD_BYTES as i64,
                ANTIGRAVITY_TITLE_MAX_STEPS as i64
            ],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .ok()?;

    for payload in rows.flatten() {
        let Some(payload) = payload else { continue };
        let Some(block) = step_text_from_fragments(extract_protobuf_text_fragments(&payload))
        else {
            continue;
        };
        if let Some(title) = block.lines().find_map(antigravity_title_line) {
            return Some(title);
        }
    }
    None
}

fn antigravity_title_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "command(",
        "read_file(",
        "write_file(",
        "read_url(",
        "mcp_",
        "sessionid",
        "toolaction",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        return None;
    }
    clean_session_title(trimmed)
}

/// The authoritative project a single Antigravity conversation belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AntigravityResolution {
    /// The conversation is anchored to one project folder (`folderUri` decoded to a
    /// Windows path, plus the project UUID for traceability).
    Project { path: PathBuf, project_uuid: String },
    /// The conversation is loose — Antigravity recorded it `outside-of-project`.
    Loose,
}

/// Map from conversation/trajectory UUID (the `.db` filename stem) to the single
/// project it belongs to, parsed from the Antigravity summaries proto.
type AntigravityProtoMap = BTreeMap<String, AntigravityResolution>;

/// Path of an Antigravity summaries proto under the Windows home for a given store
/// subdirectory (`"antigravity"` for the main store, `"antigravity-ide"` for the
/// second IDE store), if a home dir is known:
/// `~/.gemini/<store>/agyhub_summaries_proto.pb`.
fn antigravity_summaries_proto_path_in(store: &str) -> Option<PathBuf> {
    Some(
        home_dir()?
            .join(".gemini")
            .join(store)
            .join("agyhub_summaries_proto.pb"),
    )
}

/// Path of the MAIN store's summaries proto (`~/.gemini/antigravity/...`).
fn antigravity_summaries_proto_path() -> Option<PathBuf> {
    antigravity_summaries_proto_path_in("antigravity")
}

/// Process-wide caches of the parsed summaries protos, invalidated when a proto
/// file's modified-time or length changes. Parsing is O(file size) and each proto is
/// read once per `.db` otherwise, so a discovery run that lists dozens of
/// conversations parses each store's proto a single time. The two stores keep
/// separate caches so an IDE-store lookup never re-parses the (much larger) main one.
static ANTIGRAVITY_PROTO_CACHE: Mutex<Option<AntigravityProtoCache>> = Mutex::new(None);
static ANTIGRAVITY_IDE_PROTO_CACHE: Mutex<Option<AntigravityProtoCache>> = Mutex::new(None);

struct AntigravityProtoCache {
    modified: Option<SystemTime>,
    len: u64,
    map: std::sync::Arc<AntigravityProtoMap>,
}

/// The MAIN store's parsed conversation→project map, cached for the process. Returns
/// an empty map when the proto is missing/unreadable (callers then use the per-`.db`
/// fallback).
fn antigravity_proto_map() -> std::sync::Arc<AntigravityProtoMap> {
    antigravity_proto_map_cached(antigravity_summaries_proto_path(), &ANTIGRAVITY_PROTO_CACHE)
}

/// The summaries proto map to use for one conversation `.db`: the IDE store's own
/// proto when the conversation lives under `antigravity-ide/`, otherwise the main
/// store's. Keeps each store's conversations linking against their OWN project
/// registry, never the wrong store's.
fn antigravity_proto_map_for(conversation_path: &Path) -> std::sync::Arc<AntigravityProtoMap> {
    if is_antigravity_ide_path(conversation_path) {
        antigravity_proto_map_cached(
            antigravity_summaries_proto_path_in("antigravity-ide"),
            &ANTIGRAVITY_IDE_PROTO_CACHE,
        )
    } else {
        antigravity_proto_map()
    }
}

/// Shared cache read/refresh for a summaries proto at `path`, keyed on
/// modified-time + length. Empty map when the proto is missing/unreadable.
fn antigravity_proto_map_cached(
    path: Option<PathBuf>,
    cache: &Mutex<Option<AntigravityProtoCache>>,
) -> std::sync::Arc<AntigravityProtoMap> {
    let (modified, len) = path
        .as_ref()
        .filter(|p| discovery_metadata_file_exists(p))
        .and_then(|p| fs::symlink_metadata(p).ok())
        .map(|meta| (meta.modified().ok(), meta.len()))
        .unwrap_or((None, 0));

    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cache) = guard.as_ref() {
        if cache.modified == modified && cache.len == len {
            return cache.map.clone();
        }
    }
    let map = std::sync::Arc::new(
        path.as_ref()
            .map(|p| parse_antigravity_proto_map(p))
            .unwrap_or_default(),
    );
    *guard = Some(AntigravityProtoCache {
        modified,
        len,
        map: map.clone(),
    });
    map
}

/// Parse `agyhub_summaries_proto.pb` into a conversation→project map. The file is a
/// flat repeated field 1 of per-conversation summary records; each record carries
/// field 1 = conversation UUID and field 2 = a summary message whose field 17 holds
/// field 7 = `folderUri` and field 18 = project UUID / the literal
/// `outside-of-project`. Fully defensive: a truncated/garbage proto yields whatever
/// records parsed cleanly and never panics.
fn parse_antigravity_proto_map(path: &Path) -> AntigravityProtoMap {
    let Ok(mut file) = discovery_open_file_no_recall(path) else {
        return AntigravityProtoMap::new();
    };
    if file
        .metadata()
        .map(|metadata| metadata.len() > REGISTRY_MAX_BYTES)
        .unwrap_or(true)
    {
        return AntigravityProtoMap::new();
    }
    let mut bytes = Vec::new();
    if file
        .by_ref()
        .take(REGISTRY_MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > REGISTRY_MAX_BYTES
    {
        return AntigravityProtoMap::new();
    }
    let mut map = AntigravityProtoMap::new();
    // Top level: repeated records. We accept records under any top-level field
    // number (observed: field 1) so a minor format shift still parses.
    for record in protobuf_length_delimited_fields(&bytes) {
        if let Some((uuid, resolution)) = antigravity_record_resolution(record.bytes) {
            map.entry(uuid).or_insert(resolution);
        }
    }
    map
}

/// One length-delimited (wire type 2) field of a protobuf message.
struct ProtobufField<'a> {
    field: u64,
    bytes: &'a [u8],
}

/// Iterate the length-delimited fields of one protobuf message, skipping
/// varint/fixed scalars and stopping cleanly at the first malformed/truncated field
/// (so a corrupt tail never panics and never runs away). Groups and unknown wire
/// types end the walk.
fn protobuf_length_delimited_fields(bytes: &[u8]) -> Vec<ProtobufField<'_>> {
    let mut fields = Vec::new();
    let mut idx = 0usize;
    while idx < bytes.len() {
        let Some((key, next)) = read_protobuf_varint(bytes, idx) else {
            break;
        };
        idx = next;
        let field = key >> 3;
        match key & 0x7 {
            0 => {
                // varint scalar: consume and discard
                let Some((_, next)) = read_protobuf_varint(bytes, idx) else {
                    break;
                };
                idx = next;
            }
            1 => {
                // 64-bit fixed
                let Some(next) = idx.checked_add(8).filter(|n| *n <= bytes.len()) else {
                    break;
                };
                idx = next;
            }
            2 => {
                let Some((len, next)) = read_protobuf_varint(bytes, idx) else {
                    break;
                };
                let Ok(len) = usize::try_from(len) else { break };
                let Some(end) = next.checked_add(len).filter(|n| *n <= bytes.len()) else {
                    break;
                };
                fields.push(ProtobufField {
                    field,
                    bytes: &bytes[next..end],
                });
                idx = end;
            }
            5 => {
                // 32-bit fixed
                let Some(next) = idx.checked_add(4).filter(|n| *n <= bytes.len()) else {
                    break;
                };
                idx = next;
            }
            _ => break, // groups / unknown: stop, stay defensive
        }
    }
    fields
}

/// First length-delimited sub-field with the given number, decoded as a UTF-8
/// string (lossy). `None` if the field is absent or holds a nested message we
/// shouldn't read as text here.
fn protobuf_first_string(message: &[u8], field: u64) -> Option<String> {
    protobuf_length_delimited_fields(message)
        .into_iter()
        .find(|f| f.field == field)
        .map(|f| String::from_utf8_lossy(f.bytes).into_owned())
}

/// First length-delimited sub-field with the given number, as raw bytes (a nested
/// message to descend into).
fn protobuf_first_message(message: &[u8], field: u64) -> Option<&[u8]> {
    protobuf_length_delimited_fields(message)
        .into_iter()
        .find(|f| f.field == field)
        .map(|f| f.bytes)
}

/// Resolve one summary record to `(uuid, Project|Loose)`. Returns `None` when the
/// record carries no conversation UUID (so it cannot be keyed).
fn antigravity_record_resolution(record: &[u8]) -> Option<(String, AntigravityResolution)> {
    // Field 1 = conversation/trajectory UUID (the `.db` filename stem).
    let uuid = protobuf_first_string(record, 1)?;
    if uuid.is_empty() {
        return None;
    }
    // Field 2 = summary message; field 17 = the project-info sub-message.
    let resolution = protobuf_first_message(record, 2)
        .and_then(|summary| protobuf_first_message(summary, 17))
        .map(|project_info| {
            let project_uuid = protobuf_first_string(project_info, 18).unwrap_or_default();
            // field 7 = folderUri (percent-encoded). Absent / "outside-of-project"
            // both mean the conversation is loose.
            match protobuf_first_string(project_info, 7) {
                Some(folder_uri)
                    if !folder_uri.is_empty() && project_uuid != "outside-of-project" =>
                {
                    match antigravity_folder_uri_to_path(&folder_uri) {
                        Some(path) => AntigravityResolution::Project { path, project_uuid },
                        None => AntigravityResolution::Loose,
                    }
                }
                _ => AntigravityResolution::Loose,
            }
        })
        .unwrap_or(AntigravityResolution::Loose);
    Some((uuid, resolution))
}

/// Convert a percent-encoded `file://` folder URI (e.g.
/// `file:///c%3A/Work/CodeHangar`) into a Windows path (`C:\Work\CodeHangar`).
/// Does NOT require the directory to exist — existence is the resolver's gate — so a
/// proto-only conversation still yields its recorded path. Returns `None` if the URI
/// does not decode to a drive-letter path.
fn antigravity_folder_uri_to_path(folder_uri: &str) -> Option<PathBuf> {
    let decoded = percent_decode_lossy(folder_uri);
    let trimmed = decoded
        .trim()
        .strip_prefix("file://")
        .unwrap_or(decoded.trim())
        .trim_start_matches('/');
    if trimmed.len() < 2 || trimmed.as_bytes()[1] != b':' {
        return None;
    }
    if !trimmed.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let mut native = trimmed.replace('/', "\\");
    // A Windows file URI's drive designator is case-insensitive even when a
    // descendant directory is case-sensitive. Normalize that one byte at the
    // producer boundary; preserve every directory component exactly as recorded.
    native.replace_range(..1, &native[..1].to_ascii_uppercase());
    Some(PathBuf::from(native))
}

/// Decode an Antigravity registry `folderUri` to the ONE directory it names,
/// keeping it only if that EXACT path exists — no parent walk. The registry URI
/// is authoritative, so when its root has been deleted the correct answer is
/// "gone", not "the nearest surviving ancestor": `extract_file_uri_directories`'
/// walk would resolve a deleted `…\proj\sub` up to a `.git`-bearing parent and
/// misattribute the project. Returns at most one path (a registry field holds a
/// single URI). Empty when the URI is malformed or the folder no longer exists.
fn antigravity_registry_uri_directories(folder_uri: &str) -> Vec<PathBuf> {
    match antigravity_folder_uri_to_path(folder_uri) {
        Some(path) if discovery_metadata_directory_exists(&path) => vec![path],
        _ => Vec::new(),
    }
}

/// Every project root an Antigravity conversation `.db` belongs to (empty = the
/// conversation is loose). An Antigravity PROJECT spans MULTIPLE folder roots, so a
/// conversation links to ALL of its project's on-disk roots, not just the single
/// `folderUri` the summaries proto recorded for it. Resolution order:
///   1. The summaries proto (authoritative): `Project { path, project_uuid }` →
///      the deduped set of the proto `path` (if it exists) PLUS every existing root
///      in that project's OWN registry file
///      `~/.gemini/config/projects/<project_uuid>.json` (see
///      [`gemini_project_roots_for_uuid`]). May be empty if nothing exists on disk.
///      `Loose` → empty.
///   2. Fallback (UUID absent from the proto, or proto missing): the conversation's
///      own `trajectory_metadata_blob` row `id='main'`, string-scraped for its ONE
///      `file://` folderUri (→ that dir) or the literal `outside-of-project`
///      (→ empty). The conversation's `steps` payloads are never scraped for links.
///
/// Linking only to a project's own authoritative registry roots (never paths
/// scraped from step payloads) keeps the one-conversation→one-PROJECT guarantee: a
/// conversation can fan out across that project's roots but never smears into a
/// different project.
///
/// Read-only and fully defensive: any failure resolves to an empty `Vec` (loose).
fn antigravity_conversation_projects(
    db_path: &Path,
    proto_map: &AntigravityProtoMap,
) -> Vec<PathBuf> {
    antigravity_conversation_projects_in(db_path, proto_map, home_dir().as_deref())
}

/// [`antigravity_conversation_projects`] with the Gemini home directory injected, so
/// the project-registry fan-out can be exercised against a temp home in tests. `home`
/// is `None` only when no home dir is known (then a proto `Project` yields just its
/// own existing folderUri).
fn antigravity_conversation_projects_in(
    db_path: &Path,
    proto_map: &AntigravityProtoMap,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let uuid = db_path.file_stem().and_then(|stem| stem.to_str());
    if let Some(uuid) = uuid {
        match proto_map.get(uuid) {
            Some(AntigravityResolution::Project { path, project_uuid }) => {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::new();
                // The proto's own folderUri first (if it still exists on disk), then
                // the rest of the project's authoritative roots.
                if discovery_metadata_directory_exists(path) && seen.insert(candidate_key(path)) {
                    out.push(path.clone());
                }
                if let Some(home) = home {
                    for root in gemini_project_roots_for_uuid(home, project_uuid) {
                        if seen.insert(candidate_key(&root)) {
                            out.push(root);
                        }
                    }
                }
                return out;
            }
            Some(AntigravityResolution::Loose) => return Vec::new(),
            None => {} // fall through to the per-`.db` blob fallback
        }
    }
    antigravity_db_blob_project(db_path).into_iter().collect()
}

/// Fallback: resolve the conversation's project from its own
/// `trajectory_metadata_blob` row (`id='main'`, column `data`, a protobuf BLOB) by
/// string-scraping that single blob for its one `file://` folderUri or the literal
/// `outside-of-project`. Defensive: a missing table/row/column yields `None`.
fn antigravity_db_blob_project(db_path: &Path) -> Option<PathBuf> {
    let conn = open_discovery_sqlite(db_path).ok()?;
    let mut stmt = conn
        .prepare("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'")
        .ok()?;
    let blob: Vec<u8> = stmt
        .query_row([], |row| row.get::<_, Option<Vec<u8>>>(0))
        .ok()
        .flatten()?;
    antigravity_blob_folder(&blob)
}

/// Resolve one `trajectory_metadata_blob` data blob to its project folder: the first
/// `file://` URI that decodes to an existing directory wins; an `outside-of-project`
/// marker (with no usable folder URI) means loose (`None`). Pure byte/string work so
/// it is unit-testable without SQLite.
fn antigravity_blob_folder(blob: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(blob);
    extract_file_uri_directories(&text)
        .into_iter()
        .find(|dir| is_session_project_link_path(dir, false))
}

/// Render an Antigravity conversation `.db` as a readable transcript by decoding
/// the newest `steps` rows' `step_payload` protobufs. Read-only and bounded:
/// keeps the most recent steps up to `max_bytes` of extracted text, then presents
/// them oldest-first. Returns the transcript and whether earlier history was
/// dropped to fit `max_bytes`, or `None` if the database cannot be opened or has
/// no recoverable text, so the caller can fall back to its default rendering.
pub fn antigravity_conversation_transcript(
    path: &Path,
    max_bytes: usize,
) -> Option<(String, bool)> {
    antigravity_conversation_transcript_window(path, max_bytes, false)
}

pub fn antigravity_conversation_transcript_window(
    path: &Path,
    max_bytes: usize,
    load_full: bool,
) -> Option<(String, bool)> {
    if max_bytes == 0 {
        return None;
    }
    let max_bytes = if load_full { usize::MAX } else { max_bytes };
    let max_steps = progressive_transcript_item_limit(
        ANTIGRAVITY_TRANSCRIPT_MAX_STEPS,
        ANTIGRAVITY_TRANSCRIPT_MAX_BYTES,
        max_bytes,
        load_full,
    );
    let query_limit = max_steps.min(i64::MAX as usize) as i64;
    let conn = open_discovery_sqlite(path).ok()?;
    // Newest-first so a huge conversation keeps its latest turns; we reverse to
    // chronological order before returning.
    let mut stmt = conn
        .prepare("SELECT step_payload FROM steps ORDER BY idx DESC LIMIT ?1")
        .ok()?;
    let rows = stmt
        .query_map([query_limit], |row| row.get::<_, Option<Vec<u8>>>(0))
        .ok()?;

    let mut blocks: Vec<String> = Vec::new();
    let mut total = 0usize;
    let mut truncated = false;
    for payload in rows.flatten() {
        let Some(payload) = payload else { continue };
        let Some(block) = step_text_from_fragments(extract_protobuf_text_fragments(&payload))
        else {
            continue;
        };
        // +2 accounts for the blank-line separator between steps.
        if total + block.len() + 2 > max_bytes && !blocks.is_empty() {
            truncated = true;
            break;
        }
        total += block.len() + 2;
        blocks.push(block);
    }
    if blocks.is_empty() {
        return None;
    }
    // Collected newest-first; present oldest-first like a normal transcript.
    blocks.reverse();
    let mut text = String::with_capacity(total + 128);
    if truncated {
        text.push_str(
            "[Showing the most recent messages of this Antigravity conversation. Earlier messages are left out.]\n\n",
        );
    }
    text.push_str(&blocks.join("\n\n"));
    Some((text, truncated))
}

fn add_directory_if_project(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    dir: &Path,
    source: &DiscoverySource,
    source_signal_kind: &'static str,
    extra_score: u64,
) {
    let markers = project_markers_in_dir(dir);
    // Only names the folder lists get the full check (see `folder_entry_names`).
    let names = folder_entry_names(dir);
    let marker_exists = |path: &Path| {
        path.strip_prefix(dir)
            .ok()
            .is_some_and(|rest| may_hold(names.as_ref(), &rest.to_string_lossy()))
            && discovery_metadata_entry_exists(path)
    };
    let has_git = marker_exists(&dir.join(".git"));
    let cursor_rules = marker_exists(&dir.join(".cursor").join("rules"));
    let roo_rules = marker_exists(&dir.join(".roo").join("rules"));
    let continue_rules = marker_exists(&dir.join(".continue").join("rules"))
        || marker_exists(&dir.join(".continue").join("config.yaml"))
        || marker_exists(&dir.join(".continue").join("assistant"))
        || marker_exists(&dir.join(".continue").join("assistants"));
    let windsurf_rules = marker_exists(&dir.join(".windsurf").join("rules"))
        || marker_exists(&dir.join(".devin").join("rules"));
    if markers.is_empty()
        && !has_git
        && !cursor_rules
        && !roo_rules
        && !continue_rules
        && !windsurf_rules
    {
        return;
    }
    let mut score = extra_score + markers.iter().map(|marker| marker.score).sum::<u64>();
    if has_git {
        score += 18;
    }
    if cursor_rules {
        score += 16;
    }
    if roo_rules || windsurf_rules {
        score += 18;
    }
    if continue_rules {
        score += 16;
    }
    add_candidate(
        candidates,
        dir,
        source,
        source_signal_kind,
        // Runs for every folder scan (Documents, source, repos… and the folder
        // the person picked), so it states only what was found, never an AI
        // app link.
        "Project files found in this folder",
        None,
        score.max(12),
    );
    add_marker_signals(candidates, dir);
}

fn add_marker_signals(candidates: &mut BTreeMap<String, CandidateBuilder>, dir: &Path) {
    let key = candidate_key(dir);
    let Some(candidate) = candidates.get_mut(&key) else {
        return;
    };
    if candidate.markers_checked {
        return;
    }
    candidate.markers_checked = true;
    for marker in project_markers_in_dir(dir) {
        add_signal(
            candidate,
            marker.kind,
            marker.label,
            Some(marker.file_name.to_string()),
            confidence_for_score(marker.score),
            marker.score,
        );
    }
    let marker_exists = discovery_metadata_entry_exists;
    if marker_exists(&dir.join(".git")) {
        add_signal(
            candidate,
            "git_metadata",
            "Local .git metadata",
            None,
            "High",
            18,
        );
    }
    if marker_exists(&dir.join(".cursor").join("rules")) {
        add_signal(
            candidate,
            "cursor_rules_dir",
            "Cursor rules directory",
            Some(".cursor/rules".to_string()),
            "Medium",
            16,
        );
    }
    if marker_exists(&dir.join(".roo").join("rules")) {
        add_signal(
            candidate,
            "roo_rules_dir",
            "Roo Code workspace rules",
            Some(".roo/rules".to_string()),
            "Medium",
            18,
        );
    }
    if marker_exists(&dir.join(".continue").join("rules")) {
        add_signal(
            candidate,
            "continue_rules_dir",
            "Continue workspace rules",
            Some(".continue/rules".to_string()),
            "Medium",
            16,
        );
    }
    if marker_exists(&dir.join(".continue").join("config.yaml"))
        || marker_exists(&dir.join(".continue").join("assistant"))
        || marker_exists(&dir.join(".continue").join("assistants"))
    {
        add_signal(
            candidate,
            "continue_config",
            "Continue workspace config",
            Some(".continue".to_string()),
            "Medium",
            16,
        );
    }
    if marker_exists(&dir.join(".windsurf").join("rules")) {
        add_signal(
            candidate,
            "windsurf_rules_dir",
            "Windsurf workspace rules",
            Some(".windsurf/rules".to_string()),
            "Medium",
            18,
        );
    }
    if marker_exists(&dir.join(".devin").join("rules")) {
        add_signal(
            candidate,
            "devin_rules_dir",
            "Devin/Windsurf workspace rules",
            Some(".devin/rules".to_string()),
            "Medium",
            18,
        );
    }
    add_directory_activity_signal(candidate, dir);
}

fn add_candidate(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    dir: &Path,
    source: &DiscoverySource,
    signal_kind: &'static str,
    signal_label: &'static str,
    signal_detail: Option<String>,
    score: u64,
) {
    if outside_discovery_scope(dir)
        || !discovery_metadata_directory_exists(dir)
        || is_forbidden_candidate_path(dir)
        || (is_probably_system_or_noise(dir) && !has_project_identity(dir))
    {
        return;
    }
    if !has_project_identity(dir) && is_broad_container_path(dir) {
        return;
    }
    let key = candidate_key(dir);
    // The folder's size is estimated once the scan is done, only for the projects
    // the report returns (`add_candidate_estimates`), never inside a source's scan.
    let entry = candidates.entry(key).or_insert_with(|| CandidateBuilder {
        path: canonical_or_original(dir),
        ..CandidateBuilder::default()
    });
    entry.source_kinds.insert(source.kind.to_string());
    add_signal(
        entry,
        signal_kind,
        signal_label,
        signal_detail,
        confidence_for_score(score),
        score,
    );
}

fn add_session_candidate(
    sessions: &mut BTreeMap<String, SessionBuilder>,
    source_file: &Path,
    source: &DiscoverySource,
    linked_paths: &[PathBuf],
) {
    add_session_candidate_with_display(sessions, source_file, source, linked_paths, None, None);
}

fn add_session_candidate_with_display(
    sessions: &mut BTreeMap<String, SessionBuilder>,
    source_file: &Path,
    source: &DiscoverySource,
    linked_paths: &[PathBuf],
    display_name: Option<String>,
    key_suffix: Option<&str>,
) {
    // A root-scoped search keeps only conversations stored in the searched
    // folder or linked into it; skip the title read and stat for the rest.
    if outside_discovery_scope(source_file)
        && linked_paths
            .iter()
            .all(|path| outside_discovery_scope(path))
    {
        return;
    }
    let extension_task = extension_task_file_identity(source_file, &source.kind);
    if linked_paths.is_empty()
        && !is_loose_session_source_kind(&source.kind)
        && extension_task.is_none()
    {
        return;
    }
    // API and UI histories are two representations of ONE task only when the
    // exact known-store/tasks/<id> directory proves identity. Prefer a readable
    // UI timeline; if its first saved task record is missing/corrupt, preserve
    // the individual files rather than hiding a potentially usable history.
    let ui_task = extension_task.as_ref().and_then(|directory| {
        extension_ui_task_title(directory).map(|title| (directory.join("ui_messages.json"), title))
    });
    let preferred_file = ui_task
        .as_ref()
        .map(|(path, _)| path.as_path())
        .unwrap_or(source_file);
    let session_path = key_suffix
        .map(|suffix| source_file_with_fragment(source_file, suffix))
        .unwrap_or_else(|| preferred_file.to_path_buf());
    let key = candidate_key(&session_path);
    // Stat the real on-disk file (not the synthetic `#fragment` key) for recency.
    let modified_ms = file_modified_ms(source_file);
    let derived_display_name = ui_task
        .map(|(_, title)| title)
        .or_else(|| derive_claude_session_display_name(source_file, &source.kind));
    // Session titles come from several app-owned stores and are not guaranteed to
    // be short, human-authored labels. Normalise them at the shared ingestion
    // boundary so one embedded system prompt cannot dominate every session list or
    // accessibility name. Technical filename fallbacks remain unchanged.
    let display_name = display_name.and_then(|name| clean_session_title(&name));
    let display_name = match display_name {
        Some(name) if session_display_name_is_technical(&name, source_file, &source.kind) => {
            derived_display_name.or(Some(name))
        }
        Some(name) => Some(name),
        None => derived_display_name,
    };
    let entry = sessions.entry(key).or_insert_with(|| SessionBuilder {
        path: session_path,
        display_name: display_name.clone(),
        source_kind: source.kind.clone(),
        source_label: source.label.clone(),
        session_kind: session_kind_for_source(&source.kind).to_string(),
        linked_project_paths: BTreeSet::new(),
        confidence: if linked_paths.is_empty() {
            "Low".to_string()
        } else {
            "High".to_string()
        },
        modified_ms,
        wrapped_claude_session_id: None,
    });
    if entry.wrapped_claude_session_id.is_none() && is_claude_desktop_session_kind(&source.kind) {
        entry.wrapped_claude_session_id = claude_desktop_wrapped_session_id(source_file);
    }
    let should_replace_display_name = entry
        .display_name
        .as_deref()
        .map(|name| session_display_name_is_technical(name, source_file, &source.kind))
        .unwrap_or(true);
    if should_replace_display_name {
        if let Some(display_name) = display_name {
            entry.display_name = Some(display_name);
        }
    }
    for path in linked_paths {
        entry
            .linked_project_paths
            .insert(canonical_or_original(path));
    }
    if !linked_paths.is_empty() {
        entry.confidence = "High".to_string();
    }
    if extension_task.is_some() {
        entry.modified_ms = entry.modified_ms.max(modified_ms);
    }
}

fn is_extension_task_source(kind: &str) -> bool {
    kind.ends_with("_cline_tasks") || kind.ends_with("_roo_tasks")
}

/// No title/cwd guessing: the task-id directory and known extension store are
/// the identity proof. The same id in another host/profile is not merged.
fn extension_task_file_identity(file: &Path, source_kind: &str) -> Option<PathBuf> {
    let extension = if source_kind.ends_with("_cline_tasks") {
        "saoudrizwan.claude-dev"
    } else if source_kind.ends_with("_roo_tasks") {
        "rooveterinaryinc.roo-cline"
    } else {
        return None;
    };
    let filename = file.file_name()?.to_str()?;
    if !filename.eq_ignore_ascii_case("ui_messages.json")
        && !filename.eq_ignore_ascii_case("api_conversation_history.json")
    {
        return None;
    }
    let task = file.parent()?;
    let tasks = task.parent()?;
    let store = tasks.parent()?;
    if task.file_name()?.to_str()?.is_empty()
        || !tasks.file_name()?.to_str()?.eq_ignore_ascii_case("tasks")
        || !store.file_name()?.to_str()?.eq_ignore_ascii_case(extension)
        || !store
            .parent()?
            .file_name()?
            .to_str()?
            .eq_ignore_ascii_case("globalStorage")
    {
        return None;
    }
    Some(task.to_path_buf())
}

fn extension_ui_task_title(task: &Path) -> Option<String> {
    // Parse the saved JSON bytes, not the path-extraction reader's collapsed
    // escapes. Both readers retain the same no-recall open and bounded read.
    let text = read_session_prefix(&task.join("ui_messages.json"), SOURCE_FILE_BYTES)?;
    let first = text.trim_start().strip_prefix('[')?.trim_start();
    let record = serde_json::Deserializer::from_str(first)
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()?;
    if record.get("type")?.as_str()? != "say"
        || !matches!(record.get("say")?.as_str()?, "text" | "task")
        || !record.get("ts")?.is_number()
    {
        return None;
    }
    clean_session_title(record.get("text")?.as_str()?)
}

/// Best-effort epoch-millis modified time for a session source file. Returns
/// `None` when the file is gone or the clock predates the Unix epoch.
fn file_modified_ms(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|delta| delta.as_millis() as i64)
}

fn source_file_with_fragment(source_file: &Path, suffix: &str) -> PathBuf {
    let safe_suffix = suffix
        .chars()
        .map(|ch| {
            if matches!(ch, '\\' | '/' | '"' | '\'' | '<' | '>' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>();
    PathBuf::from(format!("{}#{}", source_file.to_string_lossy(), safe_suffix))
}

fn add_signal(
    candidate: &mut CandidateBuilder,
    kind: &'static str,
    label: &'static str,
    detail: Option<String>,
    confidence: &'static str,
    score: u64,
) {
    if candidate
        .signals
        .iter()
        .any(|signal| signal.kind == kind && signal.detail == detail)
    {
        return;
    }
    candidate.score = candidate.score.saturating_add(score);
    candidate.signals.push(DiscoverySignal {
        kind: kind.to_string(),
        label: label.to_string(),
        detail,
        confidence: confidence.to_string(),
    });
}

fn mark_registered_state(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    registered_roots: &[RegisteredRoot],
) {
    let registered = registered_roots
        .iter()
        .map(|root| (canonical_or_original(&root.path), root.project_id))
        .collect::<Vec<_>>();
    for candidate in candidates.values_mut() {
        for (registered_path, project_id) in &registered {
            if same_path(&candidate.path, registered_path) {
                add_signal(
                    candidate,
                    "already_registered",
                    "Already registered in Code Hangar",
                    None,
                    "High",
                    4,
                );
                candidate
                    .source_kinds
                    .insert("code_hangar_registered".to_string());
                if let Some(id) = project_id {
                    add_signal(
                        candidate,
                        "registered_project_id",
                        "Code Hangar project id",
                        Some(id.to_string()),
                        "High",
                        0,
                    );
                }
            } else if is_child_of(&candidate.path, registered_path) {
                add_signal(
                    candidate,
                    "nested_registered_root",
                    "Inside a project folder you already added",
                    Some(display_path(registered_path)),
                    "High",
                    2,
                );
            } else if is_child_of(registered_path, &candidate.path) {
                add_signal(
                    candidate,
                    "contains_registered_root",
                    "Contains a project folder you already added",
                    Some(display_path(registered_path)),
                    "High",
                    2,
                );
            }
        }
    }
}

fn add_activity_signal(
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    dir: &Path,
    source_file: &Path,
    kind: &'static str,
) {
    let key = candidate_key(dir);
    let Some(candidate) = candidates.get_mut(&key) else {
        return;
    };
    let Ok(metadata) = fs::metadata(source_file) else {
        return;
    };
    let Ok(modified) = metadata.modified() else {
        return;
    };
    if let Some((label, confidence, score)) = recency_signal(modified) {
        add_signal(
            candidate,
            kind,
            label,
            Some(display_path(source_file)),
            confidence,
            score,
        );
    }
}

fn add_directory_activity_signal(candidate: &mut CandidateBuilder, dir: &Path) {
    let Ok(metadata) = fs::metadata(dir) else {
        return;
    };
    let Ok(modified) = metadata.modified() else {
        return;
    };
    if let Some((label, confidence, score)) = recency_signal(modified) {
        add_signal(
            candidate,
            "directory_recent_activity",
            label,
            None,
            confidence,
            score.min(8),
        );
    }
}

fn recency_signal(modified: SystemTime) -> Option<(&'static str, &'static str, u64)> {
    let age = SystemTime::now().duration_since(modified).ok()?;
    if age <= Duration::from_secs(45 * 24 * 60 * 60) {
        Some(("Changed in the last 45 days", "High", 14))
    } else if age <= Duration::from_secs(180 * 24 * 60 * 60) {
        Some(("Changed in the last 6 months", "Medium", 8))
    } else {
        None
    }
}

/// In global discovery a project must be *deliberate*: listed in a local AI
/// app's project registry, or a folder a session actually worked in — not merely
/// a directory a marker scan walked into. This is the rule that keeps random
/// folders (a cloned repo never opened in an AI app, a `node_modules` sibling
/// with a stray `package.json`) out of the project list. Registered projects
/// always stay so the UI can show their status. Folder-marker evidence still
/// corroborates a deliberate project — it just can't introduce one on its own.
fn candidate_is_deliberate_project(builder: &CandidateBuilder) -> bool {
    // Signal kinds that mean "a person opened this" or "a session ran here".
    const DELIBERATE_SIGNALS: &[&str] = &[
        "app_project_registry",
        "session_path",
        "agent_report_path",
        // A folder referenced ONLY by a local Antigravity conversation is still deliberate (a
        // session ran there). The live signal kind is "antigravity_conversation_path" (emitted by
        // scan_antigravity_conversation_db); the old "decoded_project_path" was never emitted, so
        // conversation-only Antigravity projects were silently dropped from global discovery.
        "antigravity_conversation_path",
        "cursor_transcript_path",
        "sqlite_path",
        "already_registered",
    ];
    builder
        .signals
        .iter()
        .any(|signal| DELIBERATE_SIGNALS.contains(&signal.kind.as_str()))
}

/// Global discovery normally requires evidence that an AI app deliberately
/// opened a project. User-visible skill definitions are the one intentional
/// exception: they are shown only behind the UI's technical-candidates toggle
/// and are never auto-registered, but hiding them here would make the explicit
/// Codex/Claude/Cursor/Gemini/Hermes/OpenClaw skill sources ineffective.
fn candidate_is_visible_global_discovery_item(
    builder: &CandidateBuilder,
    include_technical_candidates: bool,
) -> bool {
    candidate_is_deliberate_project(builder)
        || (include_technical_candidates
            && builder
                .signals
                .iter()
                .any(|signal| signal.kind == "skill_definition"))
}

fn is_explicit_skill_source(source: &DiscoverySource) -> bool {
    source.kind.contains("skills")
}

fn finalize_candidate(builder: CandidateBuilder) -> ProjectDiscoveryCandidate {
    let already_registered = builder
        .signals
        .iter()
        .any(|signal| signal.kind == "already_registered");
    let existing_project_id = builder
        .signals
        .iter()
        .find(|signal| signal.kind == "registered_project_id")
        .and_then(|signal| signal.detail.as_ref())
        .and_then(|value| value.parse::<i64>().ok());
    let nested_under_registered = builder
        .signals
        .iter()
        .find(|signal| signal.kind == "nested_registered_root")
        .and_then(|signal| signal.detail.clone());
    let contains_registered_roots = builder
        .signals
        .iter()
        .filter(|signal| signal.kind == "contains_registered_root")
        .filter_map(|signal| signal.detail.clone())
        .collect::<Vec<_>>();
    let overlap_kind = if already_registered {
        "already_registered"
    } else if nested_under_registered.is_some() && !contains_registered_roots.is_empty() {
        "mixed_overlap"
    } else if nested_under_registered.is_some() {
        "inside_registered_root"
    } else if !contains_registered_roots.is_empty() {
        "contains_registered_root"
    } else {
        "none"
    };
    let score = builder.score.min(1_000);
    let project_kind = project_kind_for_candidate(&builder.path, &builder.signals);
    ProjectDiscoveryCandidate {
        path: display_path(&builder.path),
        display_name: builder
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| builder.path.to_string_lossy().to_string()),
        project_kind: project_kind.to_string(),
        confidence: confidence_for_total_score(score).to_string(),
        score,
        source_kinds: builder.source_kinds.into_iter().collect(),
        signals: builder.signals,
        already_registered,
        existing_project_id,
        overlap_kind: overlap_kind.to_string(),
        nested_under_registered,
        contains_registered_roots,
        // Filled by `add_candidate_estimates` for the projects the report returns.
        estimated_files: None,
        estimated_bytes: None,
        estimate_partial: false,
    }
}

/// Estimate the size of each project the report returns. A bounded walk of the
/// folder (up to 2,000 entries, each entry proven local) takes up to seconds per
/// project, so it runs once the scan is done and only for these. Made when a source
/// first found the folder, it counted against that source's time budget and could
/// cut the source's conversation list short: on the real machine (26 Sep) the Codex
/// store found 29 project folders, and estimating them was most of its 6-8 s scan.
fn add_candidate_estimates(candidates: &mut [ProjectDiscoveryCandidate]) {
    for candidate in candidates {
        // Up to 500 folders, each walked for up to 2000 entries: without this a
        // Stop pressed here waited for every remaining estimate (~20 s, 21 Nov).
        // The caller drops the whole result once cancelled, so a half-done list
        // is never shown.
        if discovery_cancelled() {
            return;
        }
        let (files, bytes, partial) = estimate_dir(Path::new(&candidate.path));
        candidate.estimated_files = files;
        candidate.estimated_bytes = bytes;
        candidate.estimate_partial = partial;
    }
}

fn finalize_sessions(
    sessions: BTreeMap<String, SessionBuilder>,
    registered_roots: &[RegisteredRoot],
) -> Vec<SessionDiscoveryCandidate> {
    let sessions = sessions
        .into_values()
        .map(|builder| {
            // A Claude desktop app session file takes the identity of the Claude Code
            // session it runs, so it folds into that transcript's row below (the
            // `.jsonl` transcript outranks the `.json` file). Its title is kept apart:
            // it is the name the desktop app shows for the conversation.
            let wrapped_identity = builder
                .wrapped_claude_session_id
                .as_ref()
                .map(|id| format!("claude-session:{id}"));
            let desktop_title = wrapped_identity.as_ref().and_then(|_| {
                builder.display_name.clone().filter(|name| {
                    !session_display_name_is_technical(name, &builder.path, &builder.source_kind)
                })
            });
            let linked_registered_project_ids = builder
                .linked_project_paths
                .iter()
                .flat_map(|path| registered_project_ids_for_path(path, registered_roots))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let association = if !linked_registered_project_ids.is_empty() {
                "registered_project"
            } else if builder.linked_project_paths.is_empty() {
                "loose_session"
            } else {
                "unregistered_project_reference"
            };
            let candidate = SessionDiscoveryCandidate {
                path: display_path(&builder.path),
                // A title taken from a conversation's first message can carry a key the
                // person pasted: masked here, like the conversation itself.
                display_name: hangar_core::redact_secrets(&builder.display_name.unwrap_or_else(
                    || {
                        builder
                            .path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| builder.path.to_string_lossy().to_string())
                    },
                ))
                .0,
                source_kind: builder.source_kind,
                source_label: builder.source_label,
                session_kind: builder.session_kind,
                confidence: builder.confidence,
                linked_project_paths: builder
                    .linked_project_paths
                    .iter()
                    .map(|path| display_path(path))
                    .collect(),
                linked_registered_project_ids,
                association: association.to_string(),
                modified_ms: builder.modified_ms,
            };
            (wrapped_identity, desktop_title, candidate)
        })
        .collect::<Vec<_>>();
    let mut by_visible_identity: BTreeMap<String, SessionDiscoveryCandidate> = BTreeMap::new();
    // Per identity, the newest desktop app title seen among the folded rows.
    let mut desktop_titles: BTreeMap<String, (Option<i64>, String)> = BTreeMap::new();
    for (wrapped_identity, desktop_title, session) in sessions {
        let key = wrapped_identity.unwrap_or_else(|| session_visible_identity_key(&session));
        if let Some(title) = desktop_title {
            if desktop_titles
                .get(&key)
                .is_none_or(|(modified_ms, _)| session.modified_ms > *modified_ms)
            {
                desktop_titles.insert(key.clone(), (session.modified_ms, title));
            }
        }
        match by_visible_identity.get(&key) {
            Some(existing)
                if session_candidate_rank(existing) > session_candidate_rank(&session) => {}
            Some(existing)
                if session_candidate_rank(existing) == session_candidate_rank(&session)
                    && existing.modified_ms.unwrap_or(i64::MIN)
                        >= session.modified_ms.unwrap_or(i64::MIN) => {}
            _ => {
                by_visible_identity.insert(key, session);
            }
        }
    }
    // A Claude Code transcript that absorbed its desktop app row shows the desktop
    // app's title, the name the person knows that conversation by.
    for (key, (_, title)) in desktop_titles {
        if let Some(session) = by_visible_identity
            .get_mut(&key)
            .filter(|session| session.source_kind == "claude_code_projects")
        {
            session.display_name = title;
        }
    }
    let mut sessions = by_visible_identity.into_values().collect::<Vec<_>>();
    sessions.sort_by(|a, b| {
        session_association_rank(&a.association)
            .cmp(&session_association_rank(&b.association))
            .then_with(|| a.source_label.cmp(&b.source_label))
            .then_with(|| {
                a.path
                    .to_ascii_lowercase()
                    .cmp(&b.path.to_ascii_lowercase())
            })
    });
    sessions
}

fn session_visible_identity_key(session: &SessionDiscoveryCandidate) -> String {
    if extension_task_file_identity(Path::new(&session.path), &session.source_kind).is_some() {
        // Proven pairs were folded during ingestion. Keep distinct task paths
        // here even when they share the same generated title and project.
        return format!(
            "extension-task-file:{}",
            candidate_key(Path::new(&session.path))
        );
    }
    if let Some((_, fragment)) = session.path.rsplit_once('#') {
        if let Some(session_id) = fragment.strip_prefix("hermes-session=") {
            return format!("hermes-session:{}", session_id.to_ascii_lowercase());
        }
        if let Some(session_id) = fragment.strip_prefix("openclaw-session=") {
            return format!("openclaw-session:{}", session_id.to_ascii_lowercase());
        }
        // Cursor in-IDE conversations all share ONE source file (state.vscdb), so the
        // generic identity below (which folds on source+name+links) would collapse
        // distinct chats that happen to share a title/workspace. Key on the
        // per-conversation `composerId` instead: only the same conversation re-read
        // ever folds.
        if let Some(conversation_id) = fragment.strip_prefix("cursor-ide-chat=") {
            return format!("cursor-ide-chat:{}", conversation_id.to_ascii_lowercase());
        }
        if let Some(session_id) = fragment.strip_prefix("opencode-session=") {
            return format!("opencode-session:{}", session_id.to_ascii_lowercase());
        }
    }
    if session.source_kind == "omp_sessions" {
        let file_path = session.path.split('#').next().unwrap_or(&session.path);
        if let Some(stem) = Path::new(file_path)
            .file_stem()
            .and_then(|value| value.to_str())
        {
            return format!("omp-session:{}", stem.to_ascii_lowercase());
        }
    }
    if session.source_kind == "openclaw_legacy_sessions" {
        if let Some(stem) = Path::new(&session.path)
            .file_stem()
            .and_then(|value| value.to_str())
        {
            return format!("openclaw-session:{}", stem.to_ascii_lowercase());
        }
    }
    // Codex rollout transcripts each carry a globally-unique session uuid in their
    // filename. Distinct archived conversations in the same project routinely share an
    // auto-generated (title, cwd) — the generic identity below would then collapse them
    // and silently hide real sessions (Codex's own store shows 27 distinct archived
    // rollouts folding to just 13 title+cwd pairs). Key on the uuid instead, so only a
    // genuinely duplicated file (the same rollout reached via two sources) ever folds.
    if session.source_kind == "codex_sessions" || session.source_kind == "codex_archived_sessions" {
        let file_path = session.path.split('#').next().unwrap_or(&session.path);
        if let Some(id) = codex_rollout_session_id(Path::new(file_path)) {
            return format!("codex-rollout:{id}");
        }
    }
    // Claude Code transcripts are per-session `.jsonl` files whose filename stem IS the
    // session uuid (e.g. `019f3315-12ff-7071-8534-04fe50ed534e.jsonl`). New code titles
    // untitled sessions from their first user message, so two DISTINCT transcripts in the
    // same project can share a `display_name` — the generic identity below (source+name+links)
    // would then collapse them and silently hide a real session. Key on the per-file uuid
    // stem instead, mirroring the Codex arm, so only the same transcript reached twice folds.
    // The stem probe also catches any Claude session .jsonl reached via another source kind;
    // a `claude_code_projects` row that is NOT a .jsonl (e.g. a state file) falls through.
    if session.source_kind == "claude_code_projects"
        || Path::new(session.path.split('#').next().unwrap_or(&session.path))
            .extension()
            .map(|ext| ext.eq_ignore_ascii_case("jsonl"))
            .unwrap_or(false)
    {
        if let Some(id) = claude_session_stem_id(&session.path) {
            return format!("claude-session:{id}");
        }
    }
    let mut linked = session
        .linked_project_paths
        .iter()
        .map(|path| candidate_key(Path::new(path)))
        .collect::<Vec<_>>();
    linked.sort();
    format!(
        "{}\n{}\n{}\n{}\n{}",
        session.session_kind.to_ascii_lowercase(),
        session.source_label.to_ascii_lowercase(),
        session.display_name.to_ascii_lowercase(),
        session.association,
        linked.join("\n")
    )
}

fn session_candidate_rank(session: &SessionDiscoveryCandidate) -> u8 {
    if session.source_kind.contains("hermes_state")
        || session.source_kind.contains("openclaw_state")
        || session.source_kind.contains("opencode_state")
    {
        return 3;
    }
    if Path::new(session.path.split('#').next().unwrap_or(&session.path))
        .extension()
        .and_then(|value| value.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("jsonl"))
        .unwrap_or(false)
    {
        return 2;
    }
    1
}

fn session_association_rank(association: &str) -> u8 {
    match association {
        "registered_project" => 0,
        "unregistered_project_reference" => 1,
        "loose_session" => 2,
        _ => 3,
    }
}

fn project_kind_for_candidate(path: &Path, signals: &[DiscoverySignal]) -> &'static str {
    if is_technical_discovery_candidate_path(path) {
        return "technical_candidate";
    }
    if signals.iter().any(|signal| {
        matches!(
            signal.kind.as_str(),
            "agent_context"
                | "claude_context"
                | "gemini_context"
                | "skill_definition"
                | "openclaw_config"
                | "agent_memory"
                | "agent_persona"
                | "cursor_rules"
                | "cursor_rules_dir"
                | "cline_rules"
                | "copilot_instructions"
                | "roo_rules_dir"
                | "windsurf_rules"
                | "windsurf_rules_dir"
                | "devin_rules_dir"
                | "continue_config"
                | "continue_rules_dir"
                | "aider_history"
                | "aider_input_history"
                | "aider_config"
                | "agent_report_path"
                | "session_path"
                | "sqlite_path"
        )
    }) {
        return "ai_assisted_project";
    }
    if signals.iter().any(|signal| {
        matches!(
            signal.kind.as_str(),
            "node_project"
                | "python_project"
                | "rust_project"
                | "go_project"
                | "compose_project"
                | "python_requirements"
                | "git_metadata"
        )
    }) {
        return "code_project";
    }
    if signals.iter().any(|signal| signal.kind == "readme") {
        return "documentation_project";
    }
    "project_candidate"
}

fn is_technical_discovery_candidate_path(path: &Path) -> bool {
    let components = path_components_lower(path);
    let technical_segments = [
        "skills",
        "custom_nodes",
        "models",
        "checkpoints",
        "resources",
        "outputs",
        "uploads",
        ".vendor",
        ".external",
        "templates",
        "envs",
        "cache",
        "caches",
    ];
    components
        .iter()
        .any(|component| technical_segments.contains(&component.as_str()))
}

fn project_markers_in_dir(dir: &Path) -> Vec<ProjectMarker> {
    memoized_folder_fact(
        dir,
        |facts| facts.markers.clone(),
        |facts, markers| facts.markers = Some(markers),
        || {
            let names = folder_entry_names(dir);
            PROJECT_MARKERS
                .iter()
                .filter(|marker| may_hold(names.as_ref(), marker.file_name))
                .filter(|marker| discovery_metadata_entry_exists(&dir.join(marker.file_name)))
                .copied()
                .collect()
        },
    )
}

/// The names in a folder, lowercased, from one listing. A walk asks some 30 marker
/// questions of every folder it reaches, and each full check proves every folder
/// above it too: on a big working folder (about 25,000 folders) that was over
/// three minutes of Find all my projects (measured 20 Nov). The listing only says
/// which markers can't be there; any name it shows still gets the full check, so
/// nothing is trusted that wasn't before. None when the folder can't be listed:
/// then every marker gets the full check, as before.
fn folder_entry_names(dir: &Path) -> Option<std::collections::HashSet<String>> {
    if is_wsl_unc_path(dir) || !hangar_fs::local_metadata_probe_allowed(dir) {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    Some(
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
            .collect(),
    )
}

/// Whether a marker (maybe a nested one such as `.cursor/rules`) can be in a folder
/// whose names are `names`: its first part has to be listed. Unknown names: maybe.
fn may_hold(names: Option<&std::collections::HashSet<String>>, marker: &str) -> bool {
    let Some(names) = names else {
        return true;
    };
    let first = marker.split(['/', '\\']).next().unwrap_or(marker);
    names.contains(&first.to_lowercase())
}

fn bounded_metadata_files(root: &Path, max_depth: usize, max_files: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0_usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        if files.len() >= max_files || depth > max_depth || discovery_cancelled() {
            break;
        }
        if !discovery_directory_listable_now(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries = entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                // `DirEntry::metadata` follows the entry on Windows. Sorting is
                // advisory, so use no-follow metadata and never touch its target.
                let modified = fs::symlink_metadata(&path)
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (path, modified, listed_as_folder(&entry))
            })
            .collect::<Vec<_>>();
        entries.sort_by(
            |(left_path, left_modified, _), (right_path, right_modified, _)| {
                right_modified
                    .cmp(left_modified)
                    .then_with(|| left_path.cmp(right_path))
            },
        );
        for (path, _, folder) in entries {
            if folder && is_traversable_dir(&path) {
                if !skip_dir(&path) {
                    queue.push_back((path, depth + 1));
                }
            } else if looks_like_metadata_file(&path) && discovery_metadata_file_exists(&path) {
                files.push(path);
                if files.len() >= max_files {
                    break;
                }
            }
        }
    }
    files
}

fn is_traversable_dir(path: &Path) -> bool {
    !skip_dir(path) && discovery_metadata_directory_exists(path)
}

/// Whether the folder listing says this entry is a folder, which it knows without
/// touching the disk again. A file, a link or a junction is never a folder to walk
/// into, so only an entry listed as a folder gets the full proof, which checks every
/// folder above it: a folder search meets up to ~1.15M entries, nearly all files.
/// An entry the listing can't type is proven the full way.
fn listed_as_folder(entry: &fs::DirEntry) -> bool {
    entry.file_type().map_or(true, |kind| kind.is_dir())
}

fn is_traversable_dir_entry(entry: &fs::DirEntry) -> bool {
    listed_as_folder(entry) && is_traversable_dir(&entry.path())
}

/// The check a walk makes right before it lists a folder, never answered from the
/// scan memo: the walk may have checked the folder long before, when it queued it,
/// and a folder swapped for a link or junction since then must not be listed.
fn discovery_directory_listable_now(path: &Path) -> bool {
    discovery_metadata_probe_allowed(path) && discovery_metadata_directory_exists_now(path)
}

fn looks_like_metadata_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "json"
            | "jsonl"
            | "md"
            | "txt"
            | "log"
            | "code-workspace"
            | "ldb"
            | "pb"
            | "pbtxt"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "vscdb"
    )
}

fn looks_like_sqlite_metadata_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "db" | "sqlite" | "sqlite3" | "vscdb"
    )
}

fn read_text_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = discovery_open_file_no_recall(path).ok()?;
    let len = file
        .metadata()
        .ok()
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let mut bytes = Vec::with_capacity(max_bytes.saturating_add(SOURCE_FILE_TAIL_BYTES));
    let mut prefix = vec![0; max_bytes];
    let read = file.read(&mut prefix).ok()?;
    bytes.extend_from_slice(&prefix[..read]);

    if len > max_bytes as u64 {
        bytes.push(b'\n');
        let tail_start = len.saturating_sub(SOURCE_FILE_TAIL_BYTES as u64);
        if file.seek(SeekFrom::Start(tail_start)).is_ok() {
            let mut tail = vec![0; SOURCE_FILE_TAIL_BYTES];
            if let Ok(tail_read) = file.read(&mut tail) {
                bytes.extend_from_slice(&tail[..tail_read]);
            }
        }
    }

    Some(
        String::from_utf8_lossy(&bytes)
            .replace("\\\\", "\\")
            .replace("\\/", "/"),
    )
}

fn extract_existing_directories(text: &str) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    let mut attempts = 0_usize;
    let decoded = percent_decode_lossy(text);
    let generic_text = agent_report_safe_text(&decoded);
    let normalized = generic_text
        .replace("file:///", "")
        .replace("file://", "")
        .replace("\\u005c", "\\")
        .replace("\\/", "/");
    // Every path found here is only a link candidate, so during a root-scoped
    // search a mention outside the searched folder is not probed on disk.
    for uri_path in
        extract_file_uri_directories_with(&generic_text, scoped_existing_directory_candidate)
    {
        if !insert_extracted_path(&mut paths, uri_path) {
            return paths.into_iter().collect();
        }
    }
    for wsl_path in
        extract_wsl_windows_directories_with(&generic_text, scoped_existing_directory_candidate)
    {
        if !insert_extracted_path(&mut paths, wsl_path) {
            return paths.into_iter().collect();
        }
    }
    for report_path in extract_agent_report_directories(&decoded) {
        if !insert_extracted_path(&mut paths, report_path) {
            return paths.into_iter().collect();
        }
    }
    for (index, _) in normalized.match_indices(":\\") {
        attempts += 1;
        if attempts > SOURCE_FILE_MAX_PATH_ATTEMPTS {
            break;
        }
        if index == 0 {
            continue;
        }
        let drive_start = index - 1;
        let drive = normalized.as_bytes()[drive_start] as char;
        if !drive.is_ascii_alphabetic() {
            continue;
        }
        let candidate = collect_path_token(&normalized[drive_start..]);
        if let Some(path) = scoped_existing_directory_candidate(&candidate) {
            if !insert_extracted_path(&mut paths, path) {
                break;
            }
        }
    }
    for (index, _) in normalized.match_indices(":/") {
        attempts += 1;
        if attempts > SOURCE_FILE_MAX_PATH_ATTEMPTS {
            break;
        }
        if index == 0 {
            continue;
        }
        let drive_start = index - 1;
        let drive = normalized.as_bytes()[drive_start] as char;
        if !drive.is_ascii_alphabetic() {
            continue;
        }
        let candidate = collect_path_token(&normalized[drive_start..]).replace('/', "\\");
        if let Some(path) = scoped_existing_directory_candidate(&candidate) {
            if !insert_extracted_path(&mut paths, path) {
                break;
            }
        }
    }
    paths.into_iter().collect()
}

fn insert_extracted_path(paths: &mut BTreeSet<PathBuf>, path: PathBuf) -> bool {
    paths.insert(path);
    paths.len() < SOURCE_FILE_MAX_EXTRACTED_PATHS
}

fn agent_report_safe_text(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for line in text.lines() {
        if looks_like_non_project_report_path_line(line) {
            continue;
        }
        safe.push_str(line);
        safe.push('\n');
    }
    safe
}

fn looks_like_non_project_report_path_line(line: &str) -> bool {
    let lower = line.trim_start().to_ascii_lowercase();
    if lower.starts_with("ficheiro:") || lower.contains("motivo da exclusão") {
        return true;
    }
    lower.contains("caminho absoluto")
        && !(lower.contains("pasta")
            || lower.contains("projecto")
            || lower.contains("projeto")
            || lower.contains("conversa"))
}

fn extract_agent_report_directories(text: &str) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("caminho") || !lower.contains("absoluto") {
            continue;
        }
        if !(lower.contains("pasta")
            || lower.contains("projecto")
            || lower.contains("projeto")
            || lower.contains("conversa"))
        {
            continue;
        }
        let Some((_, value)) = line.split_once(':') else {
            continue;
        };
        for raw_path in report_windows_path_tokens(value) {
            if let Some(path) = existing_directory_candidate(&raw_path) {
                paths.insert(path);
            }
        }
    }
    paths.into_iter().collect()
}

fn report_windows_path_tokens(value: &str) -> Vec<String> {
    let mut starts = Vec::new();
    for (index, _) in value.match_indices(":\\") {
        if index > 0 && value.as_bytes()[index - 1].is_ascii_alphabetic() {
            starts.push(index - 1);
        }
    }
    for (index, _) in value.match_indices(":/") {
        if index > 0 && value.as_bytes()[index - 1].is_ascii_alphabetic() {
            starts.push(index - 1);
        }
    }
    starts.sort_unstable();
    starts.dedup();

    let mut tokens = Vec::new();
    for (position, start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(value.len());
        let segment = &value[*start..end];
        let token = collect_report_path_token(segment);
        if !token.is_empty() {
            tokens.push(token);
        }
    }
    tokens
}

fn collect_report_path_token(input: &str) -> String {
    let mut token = String::new();
    for ch in input.chars() {
        if matches!(
            ch,
            '"' | '\''
                | '\n'
                | '\r'
                | '\t'
                | '<'
                | '>'
                | '|'
                | '?'
                | '*'
                | '{'
                | '}'
                | '['
                | ']'
                | ','
                | ';'
                | '('
        ) {
            break;
        }
        token.push(ch);
    }
    token
        .trim_matches(|ch: char| {
            ch == ')' || ch == '(' || ch == '.' || ch == ':' || ch.is_whitespace()
        })
        .to_string()
}

fn extract_wsl_windows_directories_with(
    text: &str,
    probe: fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    for (index, _) in text.match_indices("/mnt/") {
        let raw = collect_path_token(&text[index..]);
        let Some(candidate) = wsl_mount_path_to_windows(&raw) else {
            continue;
        };
        if let Some(path) = probe(&candidate) {
            paths.insert(path);
        }
    }
    paths.into_iter().collect()
}

fn wsl_mount_path_to_windows(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("/mnt/")?;
    let mut chars = rest.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() || chars.next()? != '/' {
        return None;
    }
    let remainder = chars.as_str().replace('/', "\\");
    Some(format!("{}:\\{}", drive.to_ascii_uppercase(), remainder))
}

fn extract_file_uri_directories(text: &str) -> Vec<PathBuf> {
    extract_file_uri_directories_with(text, existing_directory_candidate)
}

fn extract_file_uri_directories_with(
    text: &str,
    probe: fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    for marker in ["file:///", "file://"] {
        for (index, _) in text.match_indices(marker) {
            let raw = collect_path_token(&text[index + marker.len()..]);
            let normalized = raw.trim_start_matches('/').replace('/', "\\");
            let candidate = if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
                normalized
            } else {
                raw.replace('/', "\\")
            };
            if let Some(path) = probe(&candidate) {
                paths.insert(path);
            }
        }
    }
    paths.into_iter().collect()
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                output.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).to_string()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn collect_path_token(input: &str) -> String {
    let mut token = String::new();
    for ch in input.chars() {
        if matches!(
            ch,
            '"' | '\''
                | '\n'
                | '\r'
                | '\t'
                | '<'
                | '>'
                | '|'
                | '?'
                | '*'
                | '{'
                | '}'
                | '['
                | ']'
                | ','
                | ';'
        ) {
            break;
        }
        token.push(ch);
    }
    token
        .trim_matches(|ch: char| {
            ch == ')' || ch == '(' || ch == '.' || ch == ':' || ch.is_whitespace()
        })
        .to_string()
}

/// [`existing_directory_candidate`] for a scraped mention that is only ever a
/// link candidate. During a root-scoped search a mention outside the searched
/// folder can't reach the report (the folder found is that path or one of its
/// parents, never something inside the root), so it is not probed on disk.
fn scoped_existing_directory_candidate(raw: &str) -> Option<PathBuf> {
    if outside_discovery_scope(Path::new(raw.trim())) {
        return None;
    }
    existing_directory_candidate(raw)
}

fn existing_directory_candidate(raw: &str) -> Option<PathBuf> {
    #[cfg(test)]
    tests::EXPENSIVE_PROBES.with(|log| log.borrow_mut().push(format!("probe:{}", raw.trim())));
    // Extracted text can name an arbitrary network share. Reject generic UNC
    // before trimming or walking parents; an explicitly enabled WSL share is the
    // sole existing opt-in exception handled by the metadata helper below.
    let raw_path = Path::new(raw.trim());
    if !discovery_metadata_probe_allowed(raw_path) {
        return None;
    }
    let mut candidate = raw.trim().trim_matches('\\').to_string();
    if candidate.len() < 4 {
        return None;
    }
    // A mention scraped from text runs on until a quote or line end, and spaces
    // belong to folder names, so in a JSON note whose line breaks are written `\n`
    // the "path" can run through a whole paragraph, every `\` a level. Walking that
    // up level by level cost 9,688 disk checks for one 10 KB Antigravity note (20 Nov,
    // the reason "Antigravity brain" always ran out of time). No project folder sits
    // deeper than this, and any existing folder within it is still found.
    if Path::new(&candidate).components().count() > MENTIONED_PATH_MAX_LEVELS {
        candidate = Path::new(&candidate)
            .components()
            .take(MENTIONED_PATH_MAX_LEVELS)
            .collect::<PathBuf>()
            .to_string_lossy()
            .to_string();
    }
    while !candidate.is_empty() {
        let path = PathBuf::from(&candidate);
        if discovery_metadata_directory_exists(&path) {
            return Some(prefer_project_container_for_embedded_dependency(&path));
        }
        let next = path.parent()?.to_string_lossy().to_string();
        if next == candidate {
            return None;
        }
        candidate = next;
    }
    None
}

fn prefer_project_container_for_embedded_dependency(path: &Path) -> PathBuf {
    let components = path_components_lower(path);
    for marker in [".external", ".vendor"] {
        let Some(index) = components.iter().position(|component| component == marker) else {
            continue;
        };
        let mut ancestor = path.to_path_buf();
        for _ in index..components.len() {
            if !ancestor.pop() {
                break;
            }
        }
        if discovery_metadata_directory_exists(&ancestor) && has_project_identity(&ancestor) {
            return ancestor;
        }
    }
    path.to_path_buf()
}

fn is_meaningful_metadata_path(path: &Path) -> bool {
    if is_forbidden_candidate_path(path) {
        return false;
    }
    if is_internal_ai_state_candidate_path(path) {
        return false;
    }
    if has_project_identity(path) {
        return true;
    }
    if is_probably_system_or_noise(path) {
        return false;
    }
    if is_broad_container_path(path) {
        return false;
    }
    is_local_ai_state_folder(path)
}

fn is_session_project_link_path(path: &Path, explicit_report_path: bool) -> bool {
    if explicit_report_path {
        return session_project_link_path_now(path, true);
    }
    // The same folders are mentioned in note after note; the answer stands for the
    // scan, like the other folder facts.
    memoized_folder_fact(
        path,
        |facts| facts.mentioned_link,
        |facts, link| facts.mentioned_link = Some(link),
        || session_project_link_path_now(path, false),
    )
}

fn session_project_link_path_now(path: &Path, explicit_report_path: bool) -> bool {
    if is_forbidden_candidate_path(path)
        || is_internal_ai_state_candidate_path(path)
        || is_broad_container_path(path)
        || is_agent_scratch_path(path)
    {
        return false;
    }
    if is_probably_system_or_noise(path) && !has_project_identity(path) {
        return false;
    }
    explicit_report_path || is_meaningful_metadata_path(path)
}

/// A recorded session `cwd` is direct evidence even when the project has no
/// manifest or VCS marker. Keep that useful markerless behavior while still
/// refusing roots that are categorically not projects.
fn is_explicit_session_cwd_link_path(path: &Path) -> bool {
    if is_forbidden_candidate_path(path)
        || is_internal_ai_state_candidate_path(path)
        || is_known_broad_container_path(path)
        || is_agent_scratch_path(path)
    {
        return false;
    }
    !is_probably_system_or_noise(path) || has_project_identity(path)
}

/// Per-conversation scratch folders that agents create automatically, named by
/// date (e.g. Codex uses `…\Documents\Codex\2026-04-21-<first-prompt>` or
/// `…\codex\2026-04-23\<slug>`). These are loose conversations, never deliberate
/// projects — so they must not become project candidates, but the conversation
/// itself still surfaces as a loose, project-less session.
fn is_agent_scratch_path(path: &Path) -> bool {
    path_components_lower(path)
        .iter()
        .any(|component| is_date_prefixed_component(component))
}

/// A path component that begins with an ISO date (`YYYY-MM-DD`), optionally
/// followed by `-<slug>`. Real project folders are not named this way; agents
/// name per-conversation working directories like this.
fn is_date_prefixed_component(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && (bytes.len() == 10 || bytes[10] == b'-')
}

fn has_project_identity(path: &Path) -> bool {
    memoized_folder_fact(
        path,
        |facts| facts.project_identity,
        |facts, identity| facts.project_identity = Some(identity),
        || {
            !project_markers_in_dir(path).is_empty()
                || discovery_metadata_entry_exists(&path.join(".git"))
                || discovery_metadata_entry_exists(&path.join(".cursor").join("rules"))
                || discovery_metadata_entry_exists(&path.join(".roo").join("rules"))
                || discovery_metadata_entry_exists(&path.join(".continue").join("rules"))
                || discovery_metadata_entry_exists(&path.join(".continue").join("config.yaml"))
                || discovery_metadata_entry_exists(&path.join(".windsurf").join("rules"))
                || discovery_metadata_entry_exists(&path.join(".devin").join("rules"))
        },
    )
}

/// Find the closest ancestor that looks like a deliberate project root.
///
/// Shell-open uses this for files such as `project/docs/guide.md`: the file's
/// immediate folder is useful context, but the nearest marker-bearing ancestor
/// is the boundary that should be catalogued. No broad discovery is performed
/// here and no file contents are read.
pub fn nearest_project_root_for_path(path: &Path) -> Option<PathBuf> {
    // Determine the final entry type without following it. Reject an unsafe
    // final directory/file before looking for ancestor markers so a shell path
    // cannot turn marker discovery into a junction or UNC probe.
    if !discovery_metadata_probe_allowed(path) {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    let start = if metadata.is_dir() {
        discovery_metadata_directory_exists(path).then_some(path)?
    } else if metadata.is_file() {
        if !discovery_metadata_file_exists(path) {
            return None;
        }
        path.parent()?
    } else {
        return None;
    };
    start
        .ancestors()
        .find(|candidate| has_project_identity(candidate))
        .map(Path::to_path_buf)
}

/// Deliberate project paths the user opened in Claude Code, read from
/// `<home>/.claude.json` (the `projects` map, keyed by cwd). Works for a Windows
/// home or a WSL distro home — the format is identical.
fn read_claude_project_registry(home: &Path) -> Vec<PathBuf> {
    let Some(text) = read_raw_text_file(&home.join(".claude.json"), REGISTRY_MAX_BYTES) else {
        return Vec::new();
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| {
            value
                .get("projects")
                .and_then(serde_json::Value::as_object)
                .map(|obj| obj.keys().map(PathBuf::from).collect())
        })
        .unwrap_or_default()
}

/// Deliberate project roots Codex knows about, read from the `[projects.'<path>']`
/// tables in `<home>/.codex/config.toml`. Parsed line-by-line so no toml
/// dependency is needed (the headers are the registry). The bool is whether the
/// table's `trust_level` is `"trusted"` — a user explicitly trusting a folder in
/// Codex is a deliberate-workspace signal, on par with opening a folder as a
/// Cursor/Antigravity workspace, so such roots survive even without a marker file
/// or a second corroborating app.
fn read_codex_project_registry(home: &Path) -> Vec<(PathBuf, bool)> {
    let Some(text) =
        read_raw_text_file(&home.join(".codex").join("config.toml"), REGISTRY_MAX_BYTES)
    else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    // Index of the table whose body we are currently inside, so a `trust_level`
    // line under a header flips that entry's trusted flag. A new table header or a
    // top-level header (e.g. a different `[section]`) ends the current body.
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("[projects.") {
            let inner = rest.strip_suffix(']').unwrap_or(rest).trim();
            let path = inner.trim_matches(|ch| ch == '"' || ch == '\'');
            if path.is_empty() {
                current = None;
                continue;
            }
            current = Some(out.len());
            out.push((PathBuf::from(path), false));
            continue;
        }
        // Any other table header ends the project table body we were reading.
        if trimmed.starts_with('[') {
            current = None;
            continue;
        }
        if let Some(idx) = current {
            if let Some((key, value)) = trimmed.split_once('=') {
                if key.trim() == "trust_level" {
                    let level = value.trim().trim_matches(|ch| ch == '"' || ch == '\'');
                    if level.eq_ignore_ascii_case("trusted") {
                        out[idx].1 = true;
                    }
                }
            }
        }
    }
    out
}

/// First non-empty `"cwd"` value across a session transcript's JSONL lines.
/// Checks a top-level `cwd` and a nested `payload.cwd` (Codex records it under
/// `payload`, Claude/Hermes at the top level). Returns the path verbatim — the
/// caller decides existence/scratch. Each line is parsed with `serde_json` so
/// path escaping is handled; if a line is not valid JSON (e.g. `read_text_prefix`
/// has already collapsed `\\` to `\`, which invalidates the escapes), a tolerant
/// manual scan of that line's `"cwd":"…"` value is used as a fallback so the same
/// helper works on both raw bytes and already-decoded text.
fn extract_session_cwd(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || !line.contains("\"cwd\"") {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            let cwd = value
                .get("cwd")
                .and_then(serde_json::Value::as_str)
                .or_else(|| {
                    value
                        .get("payload")
                        .and_then(|payload| payload.get("cwd"))
                        .and_then(serde_json::Value::as_str)
                })
                .filter(|cwd| !cwd.trim().is_empty());
            if let Some(cwd) = cwd {
                return Some(PathBuf::from(cwd));
            }
            continue;
        }
        if let Some(cwd) = manual_cwd_value(line) {
            return Some(PathBuf::from(cwd));
        }
    }
    None
}

/// Tolerant extraction of a `"cwd":"…"` value from a single line that did not
/// parse as JSON. This runs on text whose JSON escapes have ALREADY been
/// collapsed (as `read_text_prefix` does: `\\`→`\`), so a lone backslash here is
/// a real Windows separator and must be preserved verbatim. Only a backslash that
/// still escapes a quote (`\"`) or another backslash (`\\`) is consumed; the value
/// ends at the next unescaped double quote.
fn manual_cwd_value(line: &str) -> Option<String> {
    let start = line.find("\"cwd\"")?;
    let rest = &line[start + "\"cwd\"".len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = after.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if matches!(chars.peek(), Some('"') | Some('\\')) => {
                value.push(chars.next().expect("peeked char is present"));
            }
            '"' => {
                let value = value.trim();
                return if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
            }
            other => value.push(other),
        }
    }
    None
}

/// Bounded raw read of a session file's first `max_bytes`, WITHOUT the
/// `read_text_prefix` escape-collapsing (which would corrupt the JSON string
/// escapes the `serde_json` parse in [`extract_session_cwd`] relies on). Used by
/// the session-cwd readers, which must see the on-disk bytes verbatim.
fn read_session_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = discovery_open_file_no_recall(path).ok()?;
    let mut buf = vec![0; max_bytes];
    let read = file.read(&mut buf).ok()?;
    buf.truncate(read);
    Some(String::from_utf8_lossy(&buf).to_string())
}

fn derive_claude_session_display_name(source_file: &Path, source_kind: &str) -> Option<String> {
    if !source_kind.contains("claude") || !is_json_session_path(source_file) {
        return None;
    }
    let text = read_session_prefix(source_file, SESSION_TITLE_PROBE_BYTES)?;
    first_user_message_title(&text)
}

fn first_user_message_title(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(title) = json_session_title(&value) {
                return Some(title);
            }
            if let Some(title) = first_user_message_title_in_value(&value) {
                return Some(title);
            }
        }
    }

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(title) = json_session_title(&value) {
            return Some(title);
        }
        if let Some(title) = first_user_message_title_in_value(&value) {
            return Some(title);
        }
    }
    None
}

fn first_user_message_title_in_value(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(title) = first_user_message_title_in_value(item) {
                    return Some(title);
                }
            }
            None
        }
        serde_json::Value::Object(map) => {
            let role = json_session_role(value)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if role == "user" || role == "human" {
                if let Some(content) =
                    json_text_content(value).and_then(|text| clean_session_title(&text))
                {
                    return Some(content);
                }
            }
            for key in [
                "messages",
                "turns",
                "completedTurns",
                "conversation",
                "entries",
                "items",
            ] {
                if let Some(title) = map.get(key).and_then(first_user_message_title_in_value) {
                    return Some(title);
                }
            }
            None
        }
        _ => None,
    }
}

fn json_session_title(value: &serde_json::Value) -> Option<String> {
    for key in ["title", "display_name", "name", "summary"] {
        if let Some(title) = value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .and_then(clean_session_title)
        {
            return Some(title);
        }
    }
    None
}

fn json_session_role(value: &serde_json::Value) -> Option<&str> {
    value
        .get("message")
        .and_then(|message| message.get("role"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| value.get("role").and_then(serde_json::Value::as_str))
        .or_else(|| value.get("type").and_then(serde_json::Value::as_str))
        .or_else(|| value.get("sender").and_then(serde_json::Value::as_str))
        .or_else(|| value.get("author").and_then(serde_json::Value::as_str))
}

fn json_text_content(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        serde_json::Value::Array(items) => {
            let parts = items
                .iter()
                .filter_map(json_text_content)
                .collect::<Vec<_>>();
            (!parts.is_empty()).then(|| parts.join(" "))
        }
        serde_json::Value::Object(map) => {
            for key in ["text", "content", "message", "body", "summary", "value"] {
                if let Some(text) = map.get(key).and_then(json_text_content) {
                    return Some(text);
                }
            }
            None
        }
        _ => None,
    }
}

fn tagged_session_title_value<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let opening = format!("<{tag}>");
    let closing = format!("</{tag}>");
    let start = text.find(&opening)? + opening.len();
    let end = text[start..].find(&closing)? + start;
    let value = text[start..end].trim();
    (!value.is_empty()).then_some(value)
}

fn command_session_title(text: &str) -> Option<String> {
    if !text.starts_with("<command-message>") && !text.starts_with("<command-name>") {
        return None;
    }
    let command = tagged_session_title_value(text, "command-name")
        .or_else(|| tagged_session_title_value(text, "command-message"))?;
    let command = command.trim_matches(['"', '\'', '`']).trim();
    if command.is_empty() {
        return None;
    }
    let command = if command.starts_with('/') || command.contains(char::is_whitespace) {
        command.to_string()
    } else {
        format!("/{command}")
    };
    Some(format!("Command {command}"))
}

fn clean_session_title(text: &str) -> Option<String> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Some wrappers store the complete system prompt as the thread title and append
    // the actual human turn after an explicit request marker. Prefer that tail only
    // for oversized labels; short titles containing the same words stay literal.
    let command_title = command_session_title(&collapsed);
    let title = if let Some(command) = command_title.as_deref() {
        command
    } else if collapsed.chars().count() > SESSION_TITLE_MAX_CHARS {
        embedded_session_request(&collapsed).unwrap_or(&collapsed)
    } else {
        &collapsed
    };
    let cleaned = title
        .trim()
        .trim_matches(['"', '\'', '`'])
        .trim()
        .to_string();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().count() <= SESSION_TITLE_MAX_CHARS {
        return Some(cleaned);
    }
    let mut title = cleaned
        .chars()
        .take(SESSION_TITLE_MAX_CHARS.saturating_sub(3))
        .collect::<String>();
    title.push_str("...");
    Some(title)
}

fn embedded_session_request(title: &str) -> Option<&str> {
    const MARKERS: &[&str] = &[
        "Pedido atual:",
        "Pedido do utilizador:",
        "Current request:",
        "User request:",
        "Actual request:",
    ];
    MARKERS
        .iter()
        .filter_map(|marker| {
            title
                .rfind(marker)
                .map(|index| (index, title[index + marker.len()..].trim()))
        })
        .filter(|(_, request)| !request.is_empty())
        .max_by_key(|(index, _)| *index)
        .map(|(_, request)| request)
}

fn is_json_session_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("jsonl") || ext.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
}

fn session_display_name_is_technical(
    display_name: &str,
    source_file: &Path,
    source_kind: &str,
) -> bool {
    if !source_kind.contains("claude") || !is_json_session_path(source_file) {
        return false;
    }
    let filename = Path::new(display_name)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(display_name)
        .trim();
    let stem = filename
        .strip_suffix(".jsonl")
        .or_else(|| filename.strip_suffix(".json"))
        .unwrap_or(filename);
    let stem = stem.strip_prefix("local_").unwrap_or(stem);
    let compact = stem.replace('-', "");
    compact.len() >= 16 && compact.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// The project root Claude Code records for one `~/.claude/projects/<escaped>/`
/// dir, read from the newest `*.jsonl`'s `"cwd"`. The directory name itself is
/// hyphen-lossy (`:`, `\`, and spaces all became `-`) so it cannot be decoded;
/// the session transcript's recorded `cwd` is the only unambiguous source.
fn claude_dir_cwd(dir: &Path) -> Option<PathBuf> {
    if !discovery_metadata_directory_exists(dir) {
        return None;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        if !discovery_metadata_file_exists(&path) {
            continue;
        }
        let modified = fs::symlink_metadata(&path)
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if newest
            .as_ref()
            .map(|(best, _)| modified > *best)
            .unwrap_or(true)
        {
            newest = Some((modified, path));
        }
    }
    let (_, newest) = newest?;
    let text = read_session_prefix(&newest, SOURCE_FILE_BYTES)?;
    extract_session_cwd(&text)
}

/// All Claude Code project roots from `<home>/.claude/projects/*/`, each read
/// from its newest session transcript's `cwd` (see [`claude_dir_cwd`]). Deduped
/// by `candidate_key`; only roots that currently exist on disk are returned.
fn claude_project_roots(home: &Path) -> Vec<PathBuf> {
    let projects_dir = home.join(".claude").join("projects");
    if !discovery_metadata_directory_exists(&projects_dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&projects_dir) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !discovery_metadata_directory_exists(&dir) {
            continue;
        }
        let Some(cwd) = claude_dir_cwd(&dir) else {
            continue;
        };
        // The recorded cwd can be a WSL share (Claude run on Windows against a WSL
        // folder); with the gate off, `is_dir` on it could cold-boot the distro at
        // startup, so such roots are skipped outright rather than statted.
        if !discovery_metadata_directory_exists(&cwd) || !is_explicit_session_cwd_link_path(&cwd) {
            continue;
        }
        if seen.insert(candidate_key(&cwd)) {
            out.push(cwd);
        }
    }
    out
}

/// Retitle already-scanned Codex rollout session candidates from the session
/// index (`~/.codex/session_index.jsonl`). Each index line is
/// `{"id":"<uuid>","thread_name":"…",…}` and the same uuid is embedded at the
/// end of the rollout filename — the index is the only place a rollout's
/// user-visible name exists, so without this the session list shows raw
/// `rollout-….jsonl` filenames. Read raw (NOT via `read_text_prefix`, whose
/// escape-collapsing corrupts JSON) and bounded; best-effort per line.
/// Allocation-light: each name is stored once and cloned only for the rollout it
/// retitles; rollouts missing from the index keep the filename fallback.
fn apply_codex_index_thread_names(
    source_file: &Path,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    let Some(text) = read_raw_text_file(source_file, SOURCE_TEXT_METADATA_MAX_BYTES) else {
        return;
    };
    let mut names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for line in text.lines() {
        // Codex writes the file with a UTF-8 BOM; serde rejects a BOM-prefixed line.
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(id) = value.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(name) = value
            .get("thread_name")
            .and_then(serde_json::Value::as_str)
            .and_then(clean_session_title)
        else {
            continue;
        };
        names.insert(id.to_ascii_lowercase(), name);
    }
    if names.is_empty() {
        return;
    }
    for session in sessions.values_mut() {
        if session.display_name.is_some() {
            continue; // a specialized scanner already titled it
        }
        let Some(id) = codex_rollout_session_id(&session.path) else {
            continue;
        };
        if let Some(name) = names.get(&id) {
            session.display_name = Some(name.clone());
        }
    }
}

/// The session uuid embedded at the end of a Codex rollout filename
/// (`rollout-<timestamp>-<uuid>.jsonl`), lowercased for index-map lookups.
/// `None` for anything that is not shaped like a rollout transcript.
fn codex_rollout_session_id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let stem = name.strip_suffix(".jsonl")?;
    if !stem.starts_with("rollout-") {
        return None;
    }
    // The uuid is the trailing 36 chars: 8-4-4-4-12 hex groups.
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    let bytes = id.as_bytes();
    let shape_ok = [8usize, 13, 18, 23].iter().all(|&i| bytes[i] == b'-')
        && id
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit());
    shape_ok.then(|| id.to_string())
}

/// The per-session identity for a Claude Code transcript: the lowercased `.jsonl`
/// filename stem, which is the session uuid Claude Code assigns each conversation
/// (e.g. `.../projects/<enc>/019f3315-12ff-7071-8534-04fe50ed534e.jsonl`). Any `#`
/// fragment (a synthetic sub-session anchor) is stripped first so the key stays
/// path-fragment-safe. Returns `None` for a path that is not a `.jsonl` file so the
/// caller can fall back to the generic identity.
fn claude_session_stem_id(path: &str) -> Option<String> {
    let file_path = path.split('#').next().unwrap_or(path);
    let name = Path::new(file_path).file_name()?.to_str()?;
    // Accept any case variant of the `.jsonl` extension (e.g. `.JSONL`).
    let dot = name.rfind('.')?;
    if !name[dot..].eq_ignore_ascii_case(".jsonl") {
        return None;
    }
    let stem = &name[..dot];
    if stem.is_empty() {
        return None;
    }
    Some(stem.to_ascii_lowercase())
}

/// Strip a Windows extended-length prefix (`\\?\C:\…`) so the path stats and keys
/// like an ordinary local path. Codex's `threads.cwd` stores 116/119 of its paths
/// in this verbatim form. The UNC verbatim form (`\\?\UNC\…`, i.e. a WSL share) is
/// deliberately LEFT untouched — the WSL gate must still recognise and block it.
fn strip_verbatim_prefix(raw: &str) -> &str {
    if raw.starts_with(r"\\?\UNC\") {
        return raw;
    }
    raw.strip_prefix(r"\\?\").unwrap_or(raw)
}

/// One Codex thread's user-facing metadata read from the `threads` table: its
/// title and recorded `cwd` (already stripped of any `\\?\` prefix). Both are
/// `Option` because a row may carry only one.
#[derive(Debug, Clone, Default)]
struct CodexThreadMeta {
    title: Option<String>,
    cwd: Option<PathBuf>,
}

/// Schema-aware view of `~/.codex/state_*.sqlite`'s `threads` table, keyed two
/// ways so a rollout session can be matched by its filename uuid first and by its
/// full `rollout_path` as a fallback.
#[derive(Debug, Default)]
struct CodexThreadsIndex {
    by_uuid: std::collections::HashMap<String, CodexThreadMeta>,
    by_rollout_key: std::collections::HashMap<String, CodexThreadMeta>,
}

/// Resolve the Codex thread-state DB to read: newest-mtime `state_*.sqlite` across
/// BOTH `<codex_home>` and `<codex_home>/sqlite` (a parallel `sqlite/state_5.sqlite`
/// exists on real machines, and a fresh `state_5.sqlite` can be newer than a stale
/// `state_5.pre-cwd-fix-*.sqlite` backup that the glob also matches). `codex_home`
/// is the source path's parent — the registered source path is one specific
/// `state_5.sqlite`, but the live DB may be the sibling copy. `None` if neither
/// directory holds a match.
fn codex_state_db_path(source_file: &Path) -> Option<PathBuf> {
    let codex_home = source_file.parent()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for dir in [codex_home.to_path_buf(), codex_home.join("sqlite")] {
        if !discovery_metadata_directory_exists(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_state_db = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| {
                    let lower = name.to_ascii_lowercase();
                    lower.starts_with("state_") && lower.ends_with(".sqlite")
                })
                .unwrap_or(false);
            if !is_state_db {
                continue;
            }
            if !discovery_metadata_file_exists(&path) {
                continue;
            }
            let modified = fs::symlink_metadata(&path)
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if best
                .as_ref()
                .map(|(best_time, _)| modified > *best_time)
                .unwrap_or(true)
            {
                best = Some((modified, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Read the Codex `threads` table (schema-aware, read-only) into a
/// [`CodexThreadsIndex`]. Modern Codex records every thread's `title` and `cwd`
/// here (119/119 non-empty on the real machine) — far richer than the
/// `session_index.jsonl` title-only join (~57% titled) and, crucially, the ONLY
/// authoritative `cwd` source for a rollout that the transcript body would
/// otherwise have to be text-mined for. `None` when the schema probe fails
/// (missing `threads` table or the `id`/`title`/`cwd`/`rollout_path` columns → an
/// older Codex layout), so the caller can fall back to the generic scan. Only
/// `cwd`/`rollout_path` are read as path sources — never any message-text column.
fn read_codex_threads_index(db_path: &Path) -> Option<CodexThreadsIndex> {
    let conn = open_discovery_sqlite(db_path).ok()?;
    // Schema probe: a `threads` table exposing exactly the columns we rely on.
    // A missing table or any missing column fails the prepare and returns `None`,
    // so pre-`threads` Codex versions cleanly fall back to the generic scan.
    let mut stmt = conn
        .prepare("SELECT id, title, cwd, rollout_path FROM threads")
        .ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .ok()?;
    let mut index = CodexThreadsIndex::default();
    for row in rows.flatten() {
        let (id, title, cwd, rollout_path) = row;
        let title = title.and_then(|value| clean_session_title(&value));
        let cwd = cwd
            .map(|value| PathBuf::from(strip_verbatim_prefix(value.trim())))
            .filter(|path| path.as_os_str().len() >= 2);
        let meta = CodexThreadMeta { title, cwd };
        if let Some(id) = id
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
        {
            index.by_uuid.insert(id, meta.clone());
        }
        if let Some(rollout_path) = rollout_path
            .map(|value| strip_verbatim_prefix(value.trim()).to_string())
            .filter(|value| !value.is_empty())
        {
            index
                .by_rollout_key
                .insert(candidate_key(Path::new(&rollout_path)), meta);
        }
    }
    if index.by_uuid.is_empty() && index.by_rollout_key.is_empty() {
        return None;
    }
    Some(index)
}

/// Retitle and project-link already-scanned Codex rollout sessions from the
/// schema-aware `threads` index. Matching is filename-uuid first, then
/// `rollout_path`; a title only fills a session that no specialized scanner
/// already named, but a `cwd` is always linked (subject to the same
/// explicit-cwd/existence policy as the rollout scan) and also surfaced as a project
/// candidate. This replaces the generic text-mining scan of the state DB, whose
/// path-fragment scraping of message columns is exactly the pollution the
/// cwd-only rollout policy forbids.
fn apply_codex_state_threads(
    db_path: &Path,
    index: &CodexThreadsIndex,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
) {
    // Collect the cwds to promote to candidates after the session borrow ends
    // (the session loop holds `&mut sessions`; candidate insertion is separate).
    let mut linked_cwds: Vec<PathBuf> = Vec::new();
    for session in sessions.values_mut() {
        // Only Codex rollout sessions are addressed by this index.
        let uuid = codex_rollout_session_id(&session.path);
        let meta = uuid
            .as_ref()
            .and_then(|uuid| index.by_uuid.get(uuid))
            .or_else(|| index.by_rollout_key.get(&candidate_key(&session.path)));
        let Some(meta) = meta else {
            continue;
        };
        // The `threads` DB is the authoritative title source, so it OVERRIDES a
        // title the `session_index.jsonl` pass (which runs earlier and covers only
        // ~57% of rollouts) may have already applied — that keeps the index a
        // pure fallback for rollouts the DB does not carry. Codex rollouts are
        // never titled by a specialized scanner, so nothing else is clobbered.
        if let Some(title) = &meta.title {
            session.display_name = Some(title.clone());
        }
        if let Some(cwd) = meta.cwd.as_ref().filter(|path| {
            !is_agent_scratch_path(path) && discovery_metadata_directory_exists(path)
        }) {
            let canonical = canonical_or_original(cwd);
            if session.linked_project_paths.insert(canonical) {
                session.confidence = "High".to_string();
            }
            linked_cwds.push(cwd.clone());
        }
    }
    let source = DiscoverySource {
        kind: "codex_state".to_string(),
        label: "ChatGPT thread state".to_string(),
        path: db_path.to_path_buf(),
        detail: None,
        mode: SourceMode::SqliteMetadata,
    };
    for cwd in linked_cwds {
        add_candidate(
            candidates,
            &cwd,
            &source,
            "session_path",
            "AI session working directory",
            Some(display_path(db_path)),
            32,
        );
        add_marker_signals(candidates, &cwd);
    }
}

/// The `cwd` a Codex rollout records in its `session_meta` (the first JSONL
/// line; `cwd` lives under `payload`, occasionally top-level). Reads only enough
/// of the file to cover that first line — the `base_instructions` blob can push
/// it past 30 KB, so a generous prefix is read.
fn codex_rollout_cwd(file: &Path) -> Option<PathBuf> {
    let text = read_session_prefix(file, SOURCE_FILE_BYTES)?;
    let first = text.lines().next()?;
    extract_session_cwd(first)
}

/// Upper bound for reading a Codex rollout's first line (`session_meta`). Its
/// `base_instructions` text put that line at 16-64 KB for 1,137 of 1,163 rollouts
/// on the real machine (26 Sep), right at the edge of a 64 KB prefix.
const CODEX_SESSION_META_MAX_BYTES: usize = 1024 * 1024;

/// What a Codex rollout's first-line `session_meta` record says about it.
#[derive(Debug)]
struct CodexRolloutHead {
    /// A sub-agent thread: a helper Codex started inside another conversation (a
    /// spawned worker or explorer, a guardian review, ...) and wrote to its own
    /// `rollout-*.jsonl` beside the conversation that started it. Codex marks it with
    /// `payload.source` = `{"subagent": ...}`; `payload.parent_thread_id` names the
    /// parent, and Codex's own index records it as that thread's child
    /// (`thread_spawn_edges`), not as a conversation of its own. Listing each one
    /// multiplied the count: on the real machine (26 Sep) 853 of 1,163 rollouts were
    /// sub-agents of 101 parent threads, exactly the 853 sub-agent rows (847 spawn
    /// edges + 6 guardian reviews) in Codex's own `threads` table.
    subagent: bool,
    /// The recorded working folder, unfiltered (`payload.cwd`, or a top-level `cwd`).
    cwd: Option<PathBuf>,
}

/// Parse a Codex rollout's first line. `None` when it cannot be read or is not a
/// `session_meta` record (such as a rollout older than that record), so an
/// uncertain file is treated as a conversation and never hidden.
fn codex_rollout_head(file: &Path) -> Option<CodexRolloutHead> {
    let line = read_first_line_verbatim(file, CODEX_SESSION_META_MAX_BYTES)?;
    let value =
        serde_json::from_str::<serde_json::Value>(line.trim_start_matches('\u{feff}').trim())
            .ok()?;
    if value.get("type").and_then(serde_json::Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = value.get("payload");
    let subagent = payload
        .and_then(|payload| payload.get("source"))
        .and_then(serde_json::Value::as_object)
        .is_some_and(|source| source.contains_key("subagent"));
    let cwd = payload
        .and_then(|payload| payload.get("cwd"))
        .or_else(|| value.get("cwd"))
        .and_then(serde_json::Value::as_str)
        .filter(|cwd| !cwd.trim().is_empty())
        .map(PathBuf::from);
    Some(CodexRolloutHead { subagent, cwd })
}

/// The first line of `path`, read verbatim (JSON escapes intact) in ~64 KB chunks.
/// `None` when the file cannot be read or the line is longer than `max_bytes`,
/// since a cut line cannot be parsed. A file without a newline is one line.
fn read_first_line_verbatim(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = discovery_open_file_no_recall(path).ok()?;
    let mut line = Vec::new();
    let mut chunk = vec![0_u8; SESSION_CWD_PROBE_CHUNK_BYTES];
    loop {
        let read = file.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        if let Some(newline) = chunk[..read].iter().position(|byte| *byte == b'\n') {
            line.extend_from_slice(&chunk[..newline]);
            break;
        }
        line.extend_from_slice(&chunk[..read]);
        if line.len() > max_bytes {
            return None;
        }
    }
    (line.len() <= max_bytes).then(|| String::from_utf8_lossy(&line).into_owned())
}

/// Line-aware bounded `cwd` probe over a rollout/transcript file HEAD, for the
/// two cases `codex_rollout_cwd`'s first-line-only read misses:
///
/// 1. Oversized files (past the 16 MiB text-scan gate) whose full-text scan is
///    skipped — all 7 real oversized Claude transcripts (incl. 425/135/91 MB)
///    still record their `cwd` within the first ~5.5 KB.
/// 2. Files whose head is a flood of cwd-less records (Claude `queue-operation`
///    lines: `{content, operation, sessionId, timestamp, type}`) that push the
///    first `cwd` well past the first line (~107 KB on the real machine).
///
/// Reads on-disk bytes verbatim in ~64 KB chunks (like `read_session_prefix`, so
/// JSON escapes survive for `extract_session_cwd`'s per-line parse), keeps only
/// whole lines, and stops at the FIRST line that yields a `cwd` or once
/// `SESSION_CWD_PROBE_MAX_BYTES` have been consumed — so it never loads a giant
/// transcript body just to find one path. Returns the raw `cwd` unfiltered; the
/// caller applies the same explicit-cwd/existence policy as the normal path.
fn probe_session_cwd(file: &Path) -> Option<PathBuf> {
    let mut handle = discovery_open_file_no_recall(file).ok()?;
    let mut consumed: u64 = 0;
    // Carry a partial trailing line across chunk boundaries so a `cwd` split by a
    // 64 KB read is not missed; only ever holds up to one line's worth of bytes.
    let mut pending = String::new();
    let mut buf = vec![0u8; SESSION_CWD_PROBE_CHUNK_BYTES];
    while consumed < SESSION_CWD_PROBE_MAX_BYTES {
        let read = handle.read(&mut buf).ok()?;
        if read == 0 {
            break;
        }
        consumed += read as u64;
        pending.push_str(&String::from_utf8_lossy(&buf[..read]));
        // Scan every COMPLETE line (all but the last, still-partial fragment).
        let mut search_from = 0;
        while let Some(newline) = pending[search_from..].find('\n') {
            let line_end = search_from + newline;
            if let Some(cwd) = extract_session_cwd(&pending[search_from..line_end]) {
                return Some(cwd);
            }
            search_from = line_end + 1;
        }
        // Keep only the unterminated tail; if a single line already exceeds the
        // whole budget (no newline yet), give up rather than grow unbounded.
        if search_from > 0 {
            pending.drain(..search_from);
        } else if pending.len() as u64 >= SESSION_CWD_PROBE_MAX_BYTES {
            break;
        }
    }
    // The final line may be unterminated (EOF without a trailing newline).
    extract_session_cwd(&pending)
}

/// Codex session working dirs from `<home>/.codex/sessions/**/rollout-*.jsonl`,
/// EXCLUDING per-conversation scratch dirs (`is_agent_scratch_path`, e.g.
/// `…\Documents\Codex\2026-06-14\<slug>`) and roots that no longer exist.
/// Deduped by `candidate_key`. The walk is bounded to the `YYYY/MM/DD` layout
/// (depth ~4 below `sessions/`) and caps the number of rollouts read so it stays
/// cheap on a machine with a long history.
fn codex_session_project_roots(home: &Path) -> Vec<PathBuf> {
    const MAX_ROLLOUTS: usize = 2000;
    const MAX_DEPTH: usize = 4;
    let sessions_dir = home.join(".codex").join("sessions");
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut read = 0_usize;
    let mut stack: Vec<(PathBuf, usize)> = vec![(sessions_dir, 0)];
    while let Some((dir, depth)) = stack.pop() {
        if read >= MAX_ROLLOUTS {
            break;
        }
        if !discovery_metadata_directory_exists(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry
                .file_type()
                .map(|file_type| file_type.is_dir())
                .unwrap_or(false);
            if is_dir {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let is_rollout = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
                .unwrap_or(false);
            if !is_rollout {
                continue;
            }
            if read >= MAX_ROLLOUTS {
                break;
            }
            read += 1;
            let Some(cwd) = codex_rollout_cwd(&path) else {
                continue;
            };
            // Same WSL-gate rule as `claude_project_roots`: a rollout cwd on a WSL
            // share must not be statted (and so cannot be listed) while the gate is off.
            if !discovery_metadata_directory_exists(&cwd)
                || !is_explicit_session_cwd_link_path(&cwd)
            {
                continue;
            }
            if seen.insert(candidate_key(&cwd)) {
                out.push(cwd);
            }
        }
    }
    out
}

/// Whether a registry-sourced path is a real, deliberate project — not a
/// per-conversation scratch dir, a system/one-off path, or a folder that no
/// longer exists. It qualifies when it was opened as a deliberate workspace
/// (e.g. a Cursor workspace), corroborated by two or more apps, or carries its
/// own project identity (markers / `.git`). This is what keeps random one-off
/// cwds (a Pictures folder an agent ran in once) out of the project list.
fn is_registry_project_path(path: &Path, deliberate_workspace: bool, app_count: usize) -> bool {
    // A registry can record a project on a WSL share even from the Windows side
    // (e.g. Claude opened in `\\wsl.localhost\…`). While the WSL gate is off, no
    // stat may touch that share — so the path cannot qualify (the checks below
    // are all filesystem probes).
    if wsl_path_blocked_by_gate(path) {
        return false;
    }
    if !discovery_metadata_directory_exists(path)
        || is_agent_scratch_path(path)
        || is_forbidden_candidate_path(path)
        || is_internal_ai_state_candidate_path(path)
        || is_broad_container_path(path)
        || (is_probably_system_or_noise(path) && !has_project_identity(path))
    {
        return false;
    }
    deliberate_workspace || app_count >= 2 || has_project_identity(path)
}

/// Deliberately-opened workspaces of a VS Code-family editor (Cursor,
/// Antigravity, …), from `<user_dir>/workspaceStorage/*/workspace.json` (the
/// `folder` field is a `file://` URI). Opening a folder as a workspace is a
/// strong, deliberate signal — stronger than a one-off cwd. All these editors
/// share the same on-disk format.
fn read_vscode_workspace_registry(user_dir: &Path) -> Vec<PathBuf> {
    let workspace_storage = user_dir.join("workspaceStorage");
    if !discovery_metadata_directory_exists(&workspace_storage) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&workspace_storage) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(text) =
            read_raw_text_file(&entry.path().join("workspace.json"), REGISTRY_MAX_BYTES)
        else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(folder) = value.get("folder").and_then(serde_json::Value::as_str) {
            out.extend(extract_file_uri_directories(&percent_decode_lossy(folder)));
        }
    }
    out
}

/// Deliberately-opened projects of Antigravity (the Gemini IDE), read from its
/// AUTHORITATIVE registry at `<gemini_home>/.gemini/config/projects/*.json` (one
/// file per project). This is a Windows-side store, distinct from the VS
/// Code-style `workspaceStorage/*/workspace.json` the editor also keeps. Each
/// file carries a `name` and a `projectResources.resources` array whose entries
/// point at the project's roots via `folderUri` and/or a nested
/// `gitFolder.folderUri` — both `file://` URIs decoded the same way as the
/// workspace reader. A project can span several roots; many live on offline
/// external drives, so `extract_file_uri_directories` keeps only ones that exist
/// on disk right now.
fn read_gemini_project_registry(gemini_home: &Path) -> Vec<PathBuf> {
    let projects_dir = gemini_home.join(".gemini").join("config").join("projects");
    if !discovery_metadata_directory_exists(&projects_dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&projects_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        out.extend(gemini_project_file_roots(&path));
    }
    out
}

/// Every existing root one Antigravity per-project registry JSON file points at:
/// the `folderUri` AND nested `gitFolder.folderUri` of each
/// `projectResources.resources[]` entry. This registry is AUTHORITATIVE, so each
/// `file://` URI is decoded to its EXACT path (via
/// [`antigravity_registry_uri_directories`]) and kept only if that exact folder
/// exists — deliberately WITHOUT `extract_file_uri_directories`' parent walk,
/// which would resolve a deleted root up to a surviving `.git`-bearing ancestor
/// and misattribute the project (4/30 real URIs point at now-deleted roots).
/// Offline external-drive roots are dropped. Defensive: an unreadable or
/// malformed file yields an empty list.
fn gemini_project_file_roots(file: &Path) -> Vec<PathBuf> {
    let Some(text) = read_raw_text_file(file, REGISTRY_MAX_BYTES) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(resources) = value
        .get("projectResources")
        .and_then(|res| res.get("resources"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for resource in resources {
        for folder in [
            resource.get("folderUri"),
            resource
                .get("gitFolder")
                .and_then(|git| git.get("folderUri")),
        ]
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        {
            out.extend(antigravity_registry_uri_directories(folder));
        }
    }
    out
}

/// All on-disk roots belonging to ONE Antigravity project, read from its own
/// authoritative registry file `<home>/.gemini/config/projects/<project_uuid>.json`.
/// An Antigravity project spans several `folderUri` roots (often including offline
/// external drives); this returns every one that exists right now, deduped by
/// `candidate_key`. Because the file is the project's own root list, every path
/// belongs to the SAME project — this is NOT path-scraping and never smears one
/// conversation across projects. Empty when the file is absent/unreadable or no
/// listed root currently exists.
fn gemini_project_roots_for_uuid(home: &Path, project_uuid: &str) -> Vec<PathBuf> {
    let file = home
        .join(".gemini")
        .join("config")
        .join("projects")
        .join(format!("{project_uuid}.json"));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for root in gemini_project_file_roots(&file) {
        if discovery_metadata_directory_exists(&root) && seen.insert(candidate_key(&root)) {
            out.push(root);
        }
    }
    out
}

/// The Antigravity per-project registry file (`<home>/.gemini/config/projects/<uuid>.json`)
/// whose own root list includes `project_root`. Backing up then deleting this file is what
/// makes Antigravity forget the project (it stops listing it). Read-only; returns the first
/// matching file. The project root must still exist on disk — the removal flow resolves this
/// BEFORE it deletes the folder, so that holds in practice.
pub fn antigravity_registry_file_for_root(project_root: &Path) -> Option<PathBuf> {
    let home = home_dir()?;
    antigravity_registry_file_for_root_in(&home, project_root)
}

fn antigravity_registry_file_for_root_in(home: &Path, project_root: &Path) -> Option<PathBuf> {
    let projects_dir = home.join(".gemini").join("config").join("projects");
    if !discovery_metadata_directory_exists(&projects_dir) {
        return None;
    }
    for entry in fs::read_dir(&projects_dir).ok()?.flatten() {
        let file = entry.path();
        if file.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if gemini_project_file_roots(&file)
            .iter()
            .any(|root| same_path(root, project_root))
        {
            return Some(file);
        }
    }
    None
}

/// Antigravity project display names (from `~/.gemini/config/projects/*.json`) keyed by
/// `candidate_key` of each existing project root. Lets a registered project surface the
/// name the user gave it in the Gemini IDE even when the folder basename differs — e.g.
/// the "ExampleProj" project is rooted at `D:\Example`, so it lists as "Example" and
/// carries this name as a "named: ExampleProj" label. Best-effort: empty when the
/// registry is absent.
pub fn antigravity_project_names() -> std::collections::HashMap<String, String> {
    match home_dir() {
        Some(home) => gemini_project_name_map(&home),
        None => std::collections::HashMap::new(),
    }
}

/// `candidate_key` for an external caller — to look a registered project's path up in
/// [`antigravity_project_names`] with the same normalization the map is keyed by.
pub fn project_path_key(path: &str) -> String {
    candidate_key(Path::new(path))
}

fn gemini_project_name_map(gemini_home: &Path) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let projects_dir = gemini_home.join(".gemini").join("config").join("projects");
    if !discovery_metadata_directory_exists(&projects_dir) {
        return map;
    }
    let Ok(entries) = fs::read_dir(&projects_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(text) = read_raw_text_file(&path, REGISTRY_MAX_BYTES) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        // Antigravity sometimes stores the project name percent-encoded (e.g.
        // "LLM%20Bench"), so decode it. Decoding also lets the API layer drop the
        // label when it just repeats the folder name ("LLM Bench").
        let Some(name) = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(|raw| percent_decode_lossy(raw.trim()).trim().to_string())
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let Some(resources) = value
            .get("projectResources")
            .and_then(|res| res.get("resources"))
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for resource in resources {
            for folder in [
                resource.get("folderUri"),
                resource
                    .get("gitFolder")
                    .and_then(|git| git.get("folderUri")),
            ]
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            {
                for dir in extract_file_uri_directories(&percent_decode_lossy(folder)) {
                    map.entry(candidate_key(&dir))
                        .or_insert_with(|| name.to_string());
                }
            }
        }
    }
    map
}

/// Per-project app attribution and "currentness", keyed by `candidate_key` of the
/// project root. Built once per call and consumed by the API layer to enrich
/// `ProjectSummary`. See [`project_app_states`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectAppState {
    /// The source app that most specifically/deliberately owns this path (e.g.
    /// `"antigravity"`, `"cursor"`, `"codex"`, `"claude"`), or `None` if no registry
    /// claims it.
    pub app: Option<String>,
    /// Every app whose registry/sessions claim this path (the primary `app` plus any
    /// others). Drives the app FILTER so a project used in Claude AND Codex is found
    /// under both, even though its badge shows only the primary.
    pub apps: Vec<String>,
    /// Whether the project is current in its owning app — present in a recent
    /// app-activity signal (Antigravity summaries proto, or a Claude
    /// `lastSessionModified`).
    pub is_current: bool,
}

/// Relative specificity of each app's registry, higher = more specific/deliberate.
/// Used to pick a single owning `app` when a path is registered by several. A
/// folder explicitly registered in Antigravity's authoritative per-project store, or
/// opened as an editor workspace, is a stronger statement of ownership than a bare
/// recorded cwd (Claude/Codex). Unknown apps sort lowest.
fn registry_app_specificity(app: &str) -> u8 {
    match app {
        "antigravity" => 5,
        "cursor" => 4,
        // OpenCode's project/worktree tables are an explicit app registry, more
        // deliberate than a session-only cwd but below an editor workspace store.
        "opencode" => 3,
        "codex" => 2,
        // OMP and Claude attribution comes from bounded session cwd metadata.
        "omp" | "claude_code" | "claude" => 1,
        _ => 0,
    }
}

/// Public app label for a registry's internal app id (the internal `"claude_code"`
/// is surfaced to the frontend as `"claude"`; others pass through).
fn registry_app_label(app: &str) -> String {
    match app {
        "claude_code" => "claude".to_string(),
        other => other.to_string(),
    }
}

fn apply_project_app_attribution(
    states: &mut std::collections::HashMap<String, ProjectAppState>,
    attribution: std::collections::HashMap<String, (String, Vec<String>)>,
) {
    for (key, (app, apps)) in attribution {
        let state = states.entry(key).or_default();
        state.app = Some(app);
        state.apps = apps;
    }
}

/// Project app attribution + currentness for every registered project root, keyed by
/// `candidate_key`. The API layer calls this AT MOST ONCE per `projects_list` and
/// looks each project up by `project_path_key(&path)`.
///
/// Currentness sources (parsed at most once each here):
///   * **Antigravity:** the project root appears as a `Project { path }` in
///     `~/.gemini/antigravity/agyhub_summaries_proto.pb` (the cached proto map). This
///     is what un-archives ExampleProj, whose conversations are `.pb` and never link
///     a `.db`.
///   * **Claude:** the root has a present `lastSessionModified` in `~/.claude.json`.
///
/// `app` attribution walks the same registries the discovery candidate pass uses
/// (Windows + each WSL distro home), keeping the most specific deliberate owner per
/// path (see [`registry_app_specificity`]). OpenCode reads only bounded path rows
/// from its SQLite store; Oh My Pi reads only bounded JSONL header prefixes.
pub fn project_app_states() -> std::collections::HashMap<String, ProjectAppState> {
    let mut states: std::collections::HashMap<String, ProjectAppState> =
        std::collections::HashMap::new();

    // Walk the Claude/Codex session trees for the Windows home ONCE and share the result
    // between app attribution (step 1) and currentness (step 6). Both previously re-walked
    // the entire Codex rollout history (up to MAX_ROLLOUTS files) and the Claude projects
    // tree independently on this hot `projects_list` path.
    let home = home_dir();
    let home_claude_roots: Vec<PathBuf> = home
        .as_ref()
        .map(|h| claude_project_roots(h))
        .unwrap_or_default();
    let home_codex_roots: Vec<PathBuf> = home
        .as_ref()
        .map(|h| codex_session_project_roots(h))
        .unwrap_or_default();
    let home_opencode_roots: Vec<PathBuf> = home
        .as_ref()
        .map(|h| opencode_project_roots_from_store(&opencode_state_db_for_home(h)))
        .unwrap_or_default();
    let home_omp_roots: Vec<PathBuf> = home
        .as_ref()
        .map(|h| omp_project_roots_from_sessions(&omp_sessions_dir_for_home(h)))
        .unwrap_or_default();

    // 1) App attribution from every registry (path key -> most specific app + all apps).
    apply_project_app_attribution(
        &mut states,
        registry_app_attribution(
            &home_claude_roots,
            &home_codex_roots,
            &home_opencode_roots,
            &home_omp_roots,
        ),
    );

    // 2) Antigravity currentness from the cached summaries proto.
    for key in antigravity_current_project_keys() {
        states.entry(key).or_default().is_current = true;
    }

    // 3) Claude currentness from ~/.claude.json lastSessionModified.
    for key in claude_current_project_keys() {
        states.entry(key).or_default().is_current = true;
    }

    // 4) Antigravity project-registry membership = current. `~/.gemini/config/projects`
    //    is Antigravity's own "my projects" list, so a folder it still lists is active
    //    even when its conversations were recorded under a different folderUri — e.g.
    //    ExampleProj is registered at D:\Example\SubA but was chatted from an
    //    external-drive mirror, so the summaries-proto path (step 2) never matches the
    //    registered root.
    //
    //    5) A Codex *trusted* folder is likewise one the user deliberately works in, so
    //    it counts as current too — keeps trusted-but-session-less Codex projects (e.g.
    //    SubProjectA, SubProjectB) out of Archived.
    if let Some(home) = home.as_ref() {
        for path in read_gemini_project_registry(home) {
            states.entry(candidate_key(&path)).or_default().is_current = true;
        }
        for (path, trusted) in read_codex_project_registry(home) {
            if trusted {
                states.entry(candidate_key(&path)).or_default().is_current = true;
            }
        }
    }
    // 6) A folder Claude Code or Codex has actually run sessions in is an active project,
    //    even with no `.claude.json`/trusted-table entry. Reuse the roots walked once above.
    for path in &home_claude_roots {
        states.entry(candidate_key(path)).or_default().is_current = true;
    }
    for path in &home_codex_roots {
        states.entry(candidate_key(path)).or_default().is_current = true;
    }
    for path in &home_opencode_roots {
        states.entry(candidate_key(path)).or_default().is_current = true;
    }
    for path in &home_omp_roots {
        states.entry(candidate_key(path)).or_default().is_current = true;
    }

    states
}

/// Path keys (via `candidate_key`) of every project root the Antigravity summaries
/// proto anchors a conversation to (the `Project { path }` resolutions). Reuses the
/// process-cached proto map, so this is effectively free after the first parse. The
/// recorded path is keyed whether or not it currently exists on disk — a project on
/// an offline external drive is still "current" in the app.
fn antigravity_current_project_keys() -> std::collections::HashSet<String> {
    antigravity_current_keys_from_map(&antigravity_proto_map())
}

/// The `Project { path }` resolutions of a parsed proto map, as path keys. Split out
/// so it can be tested with a hand-encoded map.
fn antigravity_current_keys_from_map(
    map: &AntigravityProtoMap,
) -> std::collections::HashSet<String> {
    map.values()
        .filter_map(|resolution| match resolution {
            AntigravityResolution::Project { path, .. } => Some(candidate_key(path)),
            AntigravityResolution::Loose => None,
        })
        .collect()
}

/// Path keys of Claude projects that carry a present `lastSessionModified` in
/// `~/.claude.json` (`projects` map, keyed by cwd) — Claude has recorded a session
/// for that folder, so it is current. Best-effort: empty when the file is absent or
/// unreadable. The file is small (tens of KB) and bounded by `REGISTRY_MAX_BYTES`.
fn claude_current_project_keys() -> std::collections::HashSet<String> {
    match home_dir() {
        Some(home) => claude_current_project_keys_in(&home),
        None => std::collections::HashSet::new(),
    }
}

fn claude_current_project_keys_in(home: &Path) -> std::collections::HashSet<String> {
    let mut keys = std::collections::HashSet::new();
    let Some(text) = read_raw_text_file(&home.join(".claude.json"), REGISTRY_MAX_BYTES) else {
        return keys;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return keys;
    };
    let Some(projects) = value.get("projects").and_then(serde_json::Value::as_object) else {
        return keys;
    };
    for (path, entry) in projects {
        let has_recent = entry
            .get("lastSessionModified")
            .map(|v| !v.is_null())
            .unwrap_or(false);
        if has_recent {
            keys.insert(candidate_key(Path::new(path)));
        }
    }
    keys
}

type RegistryOwners = std::collections::HashMap<String, (u8, String, BTreeSet<String>)>;

fn record_registry_owner(owners: &mut RegistryOwners, path_key: String, app: &str) {
    let specificity = registry_app_specificity(app);
    let label = registry_app_label(app);
    let entry = owners
        .entry(path_key)
        .or_insert_with(|| (specificity, label.clone(), BTreeSet::new()));
    if specificity > entry.0 {
        entry.0 = specificity;
        entry.1 = label.clone();
    }
    entry.2.insert(label);
}

fn record_editor_registry_owners(owners: &mut RegistryOwners, appdata: &Path) {
    for (directory, app) in editor_workspace_dirs(appdata) {
        for path in read_vscode_workspace_registry(&directory) {
            record_registry_owner(owners, candidate_key(&path), app);
        }
    }
}

fn record_precomputed_app_roots(
    owners: &mut RegistryOwners,
    home_claude_roots: &[PathBuf],
    home_codex_roots: &[PathBuf],
    home_opencode_roots: &[PathBuf],
    home_omp_roots: &[PathBuf],
) {
    for path in home_claude_roots {
        record_registry_owner(owners, candidate_key(path), "claude_code");
    }
    for path in home_codex_roots {
        record_registry_owner(owners, candidate_key(path), "codex");
    }
    for path in home_opencode_roots {
        record_registry_owner(owners, candidate_key(path), "opencode");
    }
    for path in home_omp_roots {
        record_registry_owner(owners, candidate_key(path), "omp");
    }
}

fn finish_registry_owners(
    owners: RegistryOwners,
) -> std::collections::HashMap<String, (String, Vec<String>)> {
    owners
        .into_iter()
        .map(|(key, (_, primary, all))| (key, (primary, all.into_iter().collect())))
        .collect()
}

/// Owning-app per project path key, derived from the same registries the discovery
/// candidate pass reads (Windows home + each WSL distro home, plus the Windows-side
/// Cursor/Antigravity workspace stores). When several apps register one path, the
/// most specific deliberate one wins (see [`registry_app_specificity`]). Returned
/// app labels are the public form (`claude_code` -> `claude`).
///
/// The root slices are precomputed once by the caller and shared so this hot path
/// does not re-walk transcript stores. OpenCode roots come from bounded SQLite path
/// queries; OMP roots come from bounded JSONL-header reads.
fn registry_app_attribution(
    home_claude_roots: &[PathBuf],
    home_codex_roots: &[PathBuf],
    home_opencode_roots: &[PathBuf],
    home_omp_roots: &[PathBuf],
) -> std::collections::HashMap<String, (String, Vec<String>)> {
    // key -> (specificity of primary, primary public label, set of ALL public labels).
    // The primary drives the badge; the full set drives the app FILTER, so a project
    // used in several apps (e.g. Claude + Codex) is found under each of them.
    let mut owners = RegistryOwners::new();

    if let Some(home) = home_dir() {
        for (path, _trusted) in read_codex_project_registry(&home) {
            record_registry_owner(&mut owners, candidate_key(&path), "codex");
        }
        for path in read_claude_project_registry(&home) {
            record_registry_owner(&mut owners, candidate_key(&path), "claude_code");
        }
        // Windows-side editor workspace stores, including VS Code-family hosts.
        if let Some(appdata) = env_path("APPDATA") {
            record_editor_registry_owners(&mut owners, &appdata);
        }
        // Antigravity's authoritative per-project store (Windows-side).
        for path in read_gemini_project_registry(&home) {
            record_registry_owner(&mut owners, candidate_key(&path), "antigravity");
        }
    }
    // A folder Claude Code or Codex has actually run sessions in is owned by that app, read
    // from the recorded session `cwd` (the Claude project dir name is hyphen-lossy; Codex
    // scratch cwds are excluded by the reader). These Windows-home roots are precomputed by
    // the caller and shared so the rollout history is walked once per projects_list.
    record_precomputed_app_roots(
        &mut owners,
        home_claude_roots,
        home_codex_roots,
        home_opencode_roots,
        home_omp_roots,
    );
    // WSL distro homes hold POSIX Claude/Codex registries; translate to the same
    // Windows-accessible keys the candidate pass dedups on.
    for distro in wsl_distros() {
        let homes = PathBuf::from(format!(r"\\wsl.localhost\{distro}\home"));
        let Ok(entries) = fs::read_dir(&homes) else {
            continue;
        };
        for entry in entries.flatten() {
            let user_home = entry.path();
            if !discovery_metadata_directory_exists(&user_home) {
                continue;
            }
            for (path, _trusted) in read_codex_project_registry(&user_home) {
                record_registry_owner(
                    &mut owners,
                    candidate_key(&translate_wsl_path(&distro, &path)),
                    "codex",
                );
            }
            for path in read_claude_project_registry(&user_home) {
                record_registry_owner(
                    &mut owners,
                    candidate_key(&translate_wsl_path(&distro, &path)),
                    "claude_code",
                );
            }
        }
    }

    finish_registry_owners(owners)
}

fn record_registry_path(
    by_path: &mut BTreeMap<String, (PathBuf, BTreeSet<&'static str>, bool)>,
    path: PathBuf,
    app: &'static str,
    deliberate_workspace: bool,
) {
    let entry = by_path
        .entry(candidate_key(&path))
        .or_insert_with(|| (path.clone(), BTreeSet::new(), false));
    entry.1.insert(app);
    entry.2 |= deliberate_workspace;
}

/// Translate a POSIX path from inside a WSL distro into a Windows-accessible
/// path. `/mnt/<drive>/…` is a Windows drive mounted into WSL → `<DRIVE>:\…`
/// (this is what lets a WSL project on `/mnt/c/...` dedup against the same
/// project discovered on Windows). Any other absolute POSIX path lives in the
/// distro's own filesystem → `\\wsl.localhost\<distro>\…`, which Windows can read
/// without sudo. A path that is not POSIX-absolute (already a Windows path) is
/// returned unchanged.
fn translate_wsl_path(distro: &str, raw: &Path) -> PathBuf {
    let Some(text) = raw.to_str() else {
        return raw.to_path_buf();
    };
    let Some(rest) = text.strip_prefix('/') else {
        return raw.to_path_buf();
    };
    if let Some(mount) = rest.strip_prefix("mnt/") {
        let mut parts = mount.splitn(2, '/');
        let drive = parts.next().unwrap_or("");
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            let tail = parts.next().unwrap_or("").replace('/', "\\");
            return PathBuf::from(format!("{}:\\{}", drive.to_ascii_uppercase(), tail));
        }
    }
    PathBuf::from(format!(
        r"\\wsl.localhost\{}\{}",
        distro,
        rest.replace('/', "\\")
    ))
}

/// Process-wide cache of `wsl.exe --list` with a short TTL. A single user action queries the
/// distro list from several call sites (discovery_sources, add_all_registry_projects,
/// registry_app_attribution, wsl_hermes_state_dbs); without this each call spawns wsl.exe and
/// — by touching `\\wsl.localhost\<distro>` — can cold-boot every installed distro. The TTL
/// collapses the repeated spawns within one action while still picking up a newly-installed
/// distro on the next action a few seconds later.
#[cfg(windows)]
static WSL_DISTRO_CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

/// Runtime gate for WSL enumeration. OFF by default so the app never spawns
/// `wsl.exe` unprompted — on a machine where WSL is present but not fully set up,
/// an unprompted `wsl.exe` call surfaces a WSL error the moment the app opens.
/// The API flips this on (from a persisted setting) only when the user confirms
/// they run AI tools inside WSL, so startup attribution stays Windows-only.
#[cfg(windows)]
static WSL_SCAN_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Enable or disable WSL enumeration at runtime (see `WSL_SCAN_ENABLED`). Called
/// by the API from the persisted `wsl_scan_enabled` setting and the Deep Scan
/// opt-in. A no-op on non-Windows, where WSL never applies.
pub fn set_wsl_scan_enabled(enabled: bool) {
    #[cfg(windows)]
    WSL_SCAN_ENABLED.store(enabled, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(windows))]
    let _ = enabled;
}

/// Whether WSL enumeration is currently enabled (Windows only; always false
/// elsewhere). Used to decide whether a Deep Scan should attempt WSL at all.
pub fn wsl_scan_enabled() -> bool {
    #[cfg(windows)]
    {
        WSL_SCAN_ENABLED.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether a path uses any UNC spelling. This is deliberately lexical: callers
/// use it before `stat`, `canonicalize`, `is_dir` or `is_file`, because even a
/// failed metadata probe can connect to a remote server or wake a WSL distro.
fn is_unc_path(path: &Path) -> bool {
    hangar_fs::path_uses_unc_syntax(path)
}

/// Whether a path points into a WSL distro share — `\\wsl.localhost\…` or the
/// legacy `\\wsl$\…`, in any separator style or case, including the verbatim
/// `\\?\UNC\wsl.localhost\…` form (`display_path` strips that prefix). Purely
/// string-based: this must never touch the filesystem, because merely statting
/// one of these UNC paths can cold-boot the distro's VM.
fn is_wsl_unc_path(path: &Path) -> bool {
    hangar_fs::path_uses_wsl_unc_syntax(path)
}

/// True when `path` is a WSL share the user has NOT opted into scanning — i.e.
/// no filesystem probe (canonicalize, stat, `is_dir`) may touch it right now.
/// The gate exists because statting `\\wsl.localhost\…` can cold-boot a distro,
/// and stored registry/session paths flow through startup attribution
/// (`projects_list` → `project_app_states`) long before any deliberate scan —
/// an opted-out user with one recorded WSL path would otherwise get WSL woken
/// the moment the app opens.
fn wsl_path_blocked_by_gate(path: &Path) -> bool {
    !wsl_scan_enabled() && is_wsl_unc_path(path)
}

/// Metadata probes used by discovery are local-only by default. WSL is the one
/// existing opt-in exception: its enumerator is explicitly enabled by the user
/// and already bounded. Arbitrary UNC shares never become implicit discovery
/// input, even if a session or application registry records one.
fn discovery_metadata_probe_allowed(path: &Path) -> bool {
    discovery_metadata_probe_allowed_with_wsl(path, wsl_scan_enabled())
}

fn discovery_metadata_probe_allowed_with_wsl(path: &Path, wsl_enabled: bool) -> bool {
    if is_unc_path(path) {
        return is_wsl_unc_path(path) && wsl_enabled;
    }
    hangar_fs::local_metadata_probe_allowed(path)
}

/// Open a discovery file through the direct-local API, except for the one UNC
/// namespace the user can explicitly enable. Keeping the WSL route separate is
/// deliberate: the local API must continue to reject every UNC spelling, while
/// discovery must still be able to read an opted-in distro without weakening
/// that shared boundary.
fn discovery_open_file_no_recall(path: &Path) -> io::Result<fs::File> {
    if !discovery_metadata_probe_allowed(path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "discovery file reads require a direct local path or an opted-in WSL path",
        ));
    }
    if is_wsl_unc_path(path) {
        hangar_fs::open_wsl_file_no_recall_after_opt_in(path)
    } else {
        hangar_fs::open_local_file_no_recall(path)
    }
}

/// Root validation uses the same split as discovery content reads. In
/// particular, an enabled WSL scan never passes through the generic local API,
/// and an arbitrary UNC or mapped drive never reaches either validator.
fn discovery_validate_scan_root(path: &Path) -> io::Result<PathBuf> {
    if !discovery_metadata_probe_allowed(path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "discovery roots require a direct local path or an opted-in WSL path",
        ));
    }
    if is_wsl_unc_path(path) {
        hangar_fs::validate_wsl_scan_root_after_opt_in(path)
    } else {
        hangar_fs::validate_local_scan_root(path)
    }
}

fn discovery_metadata_directory_exists_now(path: &Path) -> bool {
    if is_wsl_unc_path(path) {
        wsl_scan_enabled() && hangar_fs::wsl_metadata_directory_exists_after_opt_in(path)
    } else {
        hangar_fs::local_metadata_directory_exists(path)
    }
}

/// Existence/type checks for paths sourced from session metadata or registries.
/// The hangar-fs helpers prove every ancestor and inspect the final entry without
/// following ordinary symlinks, junctions or unknown reparse points.
fn discovery_metadata_directory_exists(path: &Path) -> bool {
    // The WSL gate stays live; only the disk proof is kept for the scan.
    discovery_metadata_probe_allowed(path)
        && memoized_folder_fact(
            path,
            |facts| facts.directory_exists,
            |facts, exists| facts.directory_exists = Some(exists),
            || discovery_metadata_directory_exists_now(path),
        )
}

fn discovery_metadata_entry_exists(path: &Path) -> bool {
    discovery_metadata_entry_exists_with(
        path,
        wsl_scan_enabled(),
        hangar_fs::local_metadata_entry_exists,
        hangar_fs::wsl_metadata_entry_exists_after_opt_in,
    )
}

fn discovery_metadata_entry_exists_with(
    path: &Path,
    wsl_enabled: bool,
    local_probe: impl FnOnce(&Path) -> bool,
    wsl_probe: impl FnOnce(&Path) -> bool,
) -> bool {
    if is_wsl_unc_path(path) {
        return wsl_enabled && wsl_probe(path);
    }
    hangar_fs::local_metadata_probe_allowed(path) && local_probe(path)
}

fn discovery_metadata_file_exists(path: &Path) -> bool {
    discovery_metadata_entry_exists(path)
        && fs::symlink_metadata(path)
            .map(|metadata| metadata.is_file())
            .unwrap_or(false)
}

/// Installed WSL distro names worth scanning, via `wsl.exe --list --quiet`
/// (`WSL_UTF8=1` forces UTF-8 output instead of UTF-16). System distros that back
/// container runtimes and never hold user projects are skipped. Returns empty
/// when WSL is absent or the call fails, so discovery just covers Windows. Results are
/// memoized for a short TTL (see `WSL_DISTRO_CACHE`) so repeated calls in one pass are free.
#[cfg(windows)]
fn wsl_distros() -> Vec<String> {
    // Gated OFF by default: never spawn wsl.exe unless the user has opted into WSL
    // scanning. This is what keeps the app from surfacing a WSL error at startup.
    if !WSL_SCAN_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    const TTL: Duration = Duration::from_secs(30);
    {
        let guard = WSL_DISTRO_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, distros)) = guard.as_ref() {
            if at.elapsed() < TTL {
                return distros.clone();
            }
        }
    }
    let distros = wsl_distros_uncached();
    let mut guard = WSL_DISTRO_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((Instant::now(), distros.clone()));
    distros
}

#[cfg(windows)]
fn wsl_distros_uncached() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: don't flash a console window from the desktop GUI app.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(wsl) = windows_wsl_binary() else {
        return Vec::new();
    };
    let Ok(output) = std::process::Command::new(wsl)
        .args(["--list", "--quiet"])
        .env("WSL_UTF8", "1")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().trim_matches('\u{0}').trim())
        .filter(|name| !name.is_empty() && !is_system_wsl_distro(name))
        .map(str::to_string)
        .collect()
}

/// Resolve Windows' own WSL executable without asking PATH or the app's current directory.
/// An opt-in scan must never start a same-named program supplied by a project.
#[cfg(windows)]
fn windows_wsl_binary() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut wide = vec![0u16; 32_768];
    let length = unsafe { GetSystemDirectoryW(wide.as_mut_ptr(), wide.len() as u32) } as usize;
    if length == 0 || length >= wide.len() {
        return None;
    }
    let directory = PathBuf::from(std::ffi::OsString::from_wide(&wide[..length]));
    discovery_validate_scan_root(&directory).ok()?;
    let binary = directory.join("wsl.exe");
    hangar_fs::validate_local_content_path(&binary).ok()?;
    fs::symlink_metadata(&binary)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|_| binary)
}

#[cfg(not(windows))]
fn wsl_distros() -> Vec<String> {
    Vec::new()
}

/// Distros that exist only to back a container runtime — never a place a user
/// opens projects, so they are excluded from discovery.
fn is_system_wsl_distro(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "docker-desktop" | "docker-desktop-data" | "rancher-desktop" | "rancher-desktop-data"
    )
}

/// Read every app's project registry on Windows AND inside each WSL distro, and
/// add the deliberate projects as candidates. The user runs AI agents inside WSL
/// (e.g. Claude Code / Codex in Ubuntu), so a project list that only looked at
/// Windows would miss them. WSL project paths are translated to
/// Windows-accessible paths so they dedup against Windows projects and can be
/// scanned. This is the single entry point discovery uses for registry projects.
fn add_all_registry_projects(candidates: &mut BTreeMap<String, CandidateBuilder>) {
    if let Some(home) = home_dir() {
        // VS Code-family editors store their opened workspaces under %APPDATA%.
        // They share one workspace.json format, so one reader serves them all.
        let workspace_dirs: Vec<(PathBuf, &'static str)> = env_path("APPDATA")
            .map(|appdata| editor_workspace_dirs(&appdata))
            .unwrap_or_default();
        add_registry_project_candidates(&home, &workspace_dirs, None, candidates);
    }
    for distro in wsl_distros() {
        if discovery_cancelled() {
            return;
        }
        let homes = PathBuf::from(format!(r"\\wsl.localhost\{distro}\home"));
        let Ok(entries) = fs::read_dir(&homes) else {
            continue;
        };
        for entry in entries.flatten() {
            if discovery_cancelled() {
                return;
            }
            let user_home = entry.path();
            if discovery_metadata_directory_exists(&user_home) {
                // The VS Code-family editors are Windows apps; only the home
                // registries (Claude, Codex) are read from a WSL distro.
                add_registry_project_candidates(&user_home, &[], Some(&distro), candidates);
            }
        }
    }
}

/// Read every app's explicit project registry and add the real, deliberate
/// projects as strong candidates. This is the registry-based project source: a
/// project is something the user opened in a local AI app, not a random folder a
/// marker scan stumbled on. `cursor_user_dir` is the platform's Cursor `User`
/// directories (`%APPDATA%\<Editor>\User`); these editors are Windows-side, so
/// they are only passed for the Windows home. When `distro` is `Some`, `home` is
/// a WSL distro home and the registries hold POSIX paths, so each is translated
/// to a Windows-accessible path before dedup. Antigravity's authoritative project
/// registry (`.gemini/config/projects`) is likewise a Windows-side store, read
/// only for the Windows home. Paths are deduped across apps — the same project
/// opened in several apps counts once, with corroboration — then classified by
/// `is_registry_project_path`.
fn add_registry_project_candidates(
    home: &Path,
    workspace_user_dirs: &[(PathBuf, &'static str)],
    distro: Option<&str>,
    candidates: &mut BTreeMap<String, CandidateBuilder>,
) {
    let translate = |path: PathBuf| match distro {
        Some(name) => translate_wsl_path(name, &path),
        None => path,
    };
    let mut by_path: BTreeMap<String, (PathBuf, BTreeSet<&'static str>, bool)> = BTreeMap::new();
    for path in read_claude_project_registry(home) {
        record_registry_path(&mut by_path, translate(path), "claude_code", false);
    }
    for (path, trusted) in read_codex_project_registry(home) {
        // A folder the user trusted in Codex is a deliberate workspace; an
        // untrusted/one-off cwd is not (it still needs identity or a second app).
        record_registry_path(&mut by_path, translate(path), "codex", trusted);
    }
    for (dir, app) in workspace_user_dirs {
        for path in read_vscode_workspace_registry(dir) {
            record_registry_path(&mut by_path, path, app, true);
        }
    }
    // Antigravity's authoritative project registry is a Windows-side store, so it
    // is read only for the Windows home (`distro` is `None`), never per WSL distro.
    if distro.is_none() {
        for path in read_gemini_project_registry(home) {
            record_registry_path(&mut by_path, path, "antigravity", true);
        }
        // A folder Claude Code or Codex actually ran sessions in is a deliberate
        // project (read from the recorded session `cwd`). The session readers are
        // Windows-side here; WSL session trees are not walked. `deliberate_workspace`
        // is true so a marker-less root still survives `is_registry_project_path`.
        for path in claude_project_roots(home) {
            record_registry_path(&mut by_path, path, "claude_code", true);
        }
        for path in codex_session_project_roots(home) {
            record_registry_path(&mut by_path, path, "codex", true);
        }
    }

    for (_, (path, apps, deliberate_workspace)) in by_path {
        if !is_registry_project_path(&path, deliberate_workspace, apps.len()) {
            continue;
        }
        let source = DiscoverySource {
            kind: "app_project_registry".to_string(),
            label: "AI app project list".to_string(),
            path: path.clone(),
            detail: Some("Listed in one of your AI apps' project lists.".to_string()),
            mode: SourceMode::TextMetadata,
        };
        add_candidate(
            candidates,
            &path,
            &source,
            "app_project_registry",
            "Deliberately opened in a local AI app",
            None,
            44,
        );
        add_marker_signals(candidates, &path);
    }
}

fn is_local_ai_state_folder(path: &Path) -> bool {
    let components = path_components_lower(path);
    component_sequence_contains(&components, &[".codex", "sessions"])
        || component_sequence_contains(&components, &[".codex", "archived_sessions"])
        || component_sequence_contains(&components, &[".codex", "skills"])
        || component_sequence_contains(&components, &[".claude", "projects"])
        || component_sequence_contains(&components, &[".claude", "sessions"])
        || component_sequence_contains(&components, &[".claude", "skills"])
        || component_sequence_contains(&components, &[".cursor", "skills"])
        || component_sequence_contains(&components, &[".cursor", "skills-cursor"])
        || component_sequence_contains(&components, &[".gemini", "skills"])
        // The cross-tool skill root several agents now read, and Copilot's own.
        || component_sequence_contains(&components, &[".agents", "skills"])
        || component_sequence_contains(&components, &[".copilot", "skills"])
        || component_sequence_contains(&components, &[".openclaw", "sessions"])
        || component_sequence_contains(&components, &[".openclaw", "skills"])
        || component_sequence_contains(&components, &[".nemoclaw", "sessions"])
        || component_sequence_contains(&components, &[".nemoclaw", "skills"])
        || component_sequence_contains(&components, &[".nemoclaw", "sandboxes"])
        || component_sequence_contains(&components, &[".hermes"])
        || component_sequence_contains(&components, &[".gemini", "antigravity", "brain"])
        || component_sequence_contains(&components, &[".gemini", "antigravity", "conversations"])
        || component_sequence_contains(&components, &[".gemini", "antigravity", "scratch"])
        // Second Antigravity IDE store: treat its session trees as AI state too.
        || component_sequence_contains(&components, &[".gemini", "antigravity-ide", "brain"])
        || component_sequence_contains(&components, &[".gemini", "antigravity-ide", "conversations"])
}

fn should_list_session_file(source_file: &Path, kind: &str) -> bool {
    if is_extension_task_source(kind) {
        return extension_task_file_identity(source_file, kind).is_some();
    }
    if kind == "omp_sessions" {
        // Oh My Pi stores sidecar logs/markdown beside real conversations. Only
        // its versioned JSONL files carry an authoritative session header/cwd.
        return source_file
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("jsonl"));
    }
    if kind == "gemini_antigravity_brain" || kind == "gemini_antigravity_ide_brain" {
        // The brain `transcript.jsonl` FREEZES once the conversation migrates into
        // `conversations/<uuid>.db`, so it is no longer surfaced as the chat — the
        // live `.db` (handled by `scan_antigravity_conversation_db`) is. The brain
        // tree is still scanned for project-path signals, just not listed here. The
        // second IDE store's brain (`antigravity_ide_brain`) is treated identically.
        return false;
    }
    if kind == "claude_local_agent_sessions" || kind == "claude_app_sessions" {
        return is_claude_local_json_session_file(source_file);
    }
    if kind == "claude_code_sessions"
        && source_file
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        // `<claude-home>/sessions/*.json` are per-PID lock/heartbeat files
        // (`{pid, sessionId, cwd, …}`), not conversations — a "13464.json" row is
        // noise. The source is still scanned: its recorded cwd keeps feeding the
        // project-attribution and recent-activity signals below the listing gate.
        return false;
    }
    if kind == "claude_code_projects" {
        // A Claude Code conversation is `<Claude home>/projects/<project>/<id>.jsonl`.
        // Everything nested deeper belongs to one of those sessions (its sub-agent and
        // workflow transcripts, workflow journals and run state, saved tool output)
        // and `memory/` holds notes, so none of them is a conversation of its own. They
        // are still scanned, so their recorded folders keep feeding project signals.
        return is_claude_code_transcript_file(source_file)
            && !is_session_support_metadata_file(source_file);
    }
    is_listable_session_source_kind(kind) && !is_session_support_metadata_file(source_file)
}

/// `<…>/projects/<project>/<id>.jsonl`: the one on-disk shape of a Claude Code
/// conversation (Windows, WSL, or a custom `CLAUDE_CONFIG_DIR` alike).
fn is_claude_code_transcript_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("projects"))
}

/// The frozen Antigravity brain transcript marker
/// (`<task>/.system_generated/logs/transcript.jsonl`). No longer listed as a
/// session (see `should_list_session_file`); retained as a named predicate so the
/// exclusion stays explicit and testable.
#[cfg(test)]
fn is_antigravity_brain_session_marker_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|name| name.eq_ignore_ascii_case("transcript.jsonl"))
        .unwrap_or(false)
        && component_sequence_contains(&path_components_lower(path), &[".system_generated", "logs"])
}

fn is_claude_local_json_session_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with("local_") && lower.ends_with(".json")
        })
        .unwrap_or(false)
}

/// The Claude desktop app's own session lists (Code sessions and agent sessions).
fn is_claude_desktop_session_kind(kind: &str) -> bool {
    kind == "claude_app_sessions" || kind == "claude_local_agent_sessions"
}

/// Largest Claude desktop app session file read whole to find the session it runs.
/// The real files are single-line JSON of up to ~207 KB (26 Sep), so the 64 KB
/// prefix the path scan reads cannot be parsed.
const CLAUDE_DESKTOP_SESSION_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The Claude Code session a Claude desktop app session file runs: its top-level
/// `cliSessionId`, lowercased. The desktop app lists `local_<id>.json` in its own
/// sidebar and runs the conversation as a Claude Code session whose transcript is
/// `<Claude home>/projects/<project>/<cliSessionId>.jsonl`, so both files are ONE
/// conversation. Counted on the real machine (26 Sep): 73 of 81 desktop files named
/// one of the 58 transcripts, 17 transcripts by two desktop files each.
fn claude_desktop_wrapped_session_id(file: &Path) -> Option<String> {
    if !is_claude_local_json_session_file(file) {
        return None;
    }
    let text = read_raw_text_file(file, CLAUDE_DESKTOP_SESSION_MAX_BYTES)?;
    let value =
        serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()?;
    let id = value
        .get("cliSessionId")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();
    is_hyphenated_uuid(&id).then_some(id)
}

/// `8-4-4-4-12` hex groups, the shape of every Claude Code session id.
fn is_hyphenated_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn is_listable_session_source_kind(kind: &str) -> bool {
    is_loose_session_source_kind(kind)
        // Claude Code conversation transcripts (~/.claude/projects/<dir>/*.jsonl) —
        // the kind has no "session"/"transcript" token, so list it explicitly.
        || kind == "claude_code_projects"
        || kind.contains("_tasks")
        || kind.contains("copilot_chat")
        || kind.contains("cody")
}

fn is_loose_session_source_kind(kind: &str) -> bool {
    kind.contains("session")
        || kind.contains("transcript")
        || kind.contains("conversation")
        || kind.contains("brain")
        || kind.contains("antigravity_conversations")
        || kind == "opencode_state"
        // Cursor in-IDE chats: many have no resolvable workspace (drafts / hashed-only
        // workspace ids), so they must be allowed to list as loose like other chats.
        || kind == "cursor_ide_chats"
}

fn is_session_support_metadata_file(path: &Path) -> bool {
    let components = path_components_lower(path);
    if components.iter().any(|component| {
        matches!(
            component.as_str(),
            "artifacts"
                | "scratch"
                | "uploads"
                | "outputs"
                | "node_modules"
                | "cache"
                | "caches"
                // Claude Code nests internal subagent transcripts under
                // <session>/subagents/agent-*.jsonl — list the main conversation,
                // not the dozens of internal agent runs.
                | "subagents"
        )
    }) || component_sequence_contains(&components, &[".claude", "tasks"])
        || component_sequence_contains(&components, &[".claude", "plugins"])
        || component_sequence_contains(&components, &[".system_generated", "messages"])
        || component_sequence_contains(&components, &[".system_generated", "steps"])
        || component_sequence_contains(&components, &[".system_generated", "tasks"])
    {
        return true;
    }
    let Some(name) = path
        .file_name()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
    else {
        return false;
    };
    matches!(
        name.as_str(),
        ".claude.json"
            | "audit.jsonl"
            | "artifacts.json"
            | "blocklist.json"
            | "cowork-clientdata-cache.json"
            | "cowork-gb-cache.json"
            | "db-shm"
            | "db-wal"
            | "package-lock.json"
            | "package.json"
            | "scheduled-tasks.json"
            | "spaces.json"
            | "settings.local.json"
            | "skill.md"
    ) || name.ends_with("-cache.json")
        || name.ends_with(".db-shm")
        || name.ends_with(".db-wal")
        || name.ends_with(".metadata.json")
        || name.contains(".resolved")
}

fn session_kind_for_source(kind: &str) -> &'static str {
    // WSL kinds are `wsl_<distro>_<user>_<app>_…`: the distro and user segments are
    // free text (a user called `roo` or `claude`), so the label comes only from the
    // app token. The tail after it (`sessions`, `state`, `home`…) never names an
    // app, so the last app token is the source's app.
    if kind.starts_with("wsl_") {
        return match wsl_kind_app_token(kind) {
            Some("hermes" | "nemoclaw") => "Hermes/NemoClaw",
            Some("openclaw") => "OpenClaw",
            Some("claude") => "Claude",
            Some("codex") => "ChatGPT",
            _ => "Other AI app",
        };
    }
    // An extension owns its task even when its store is hosted by another AI
    // editor (for example cursor_cline_tasks or antigravity_copilot_chat).
    if let Some(label) = extension_app_for_source(kind) {
        label
    } else if kind.contains("opencode") {
        "OpenCode"
    } else if kind.contains("omp") {
        "Oh My Pi"
    } else if kind.contains("codex") {
        "ChatGPT"
    } else if kind.contains("claude") {
        "Claude"
    } else if kind.contains("cursor") {
        "Cursor"
    } else if kind.contains("antigravity") || kind.contains("gemini") {
        // Gemini CLI is switched off (RETIRED_APPS); every kept `gemini_*` store
        // is Antigravity's.
        "Antigravity"
    } else if kind.contains("openclaw") {
        "OpenClaw"
    } else if kind.contains("nemoclaw") || kind.contains("hermes") {
        "Hermes/NemoClaw"
    } else if kind.contains("zed") {
        "Zed"
    } else {
        "Other AI app"
    }
}

fn extension_app_for_source(kind: &str) -> Option<&'static str> {
    let tokens = kind.split('_').collect::<Vec<_>>();
    [
        ("copilot", "GitHub Copilot"),
        ("cody", "Sourcegraph Cody"),
        ("continue", "Continue"),
        ("roo", "Roo Code"),
        ("cline", "Cline"),
        ("kilo", "Kilo Code"),
    ]
    .into_iter()
    .find_map(|(token, label)| tokens.contains(&token).then_some(label))
}

fn decode_cursor_project_store_dir(path: &Path) -> Option<PathBuf> {
    let name = path.file_name().and_then(|value| value.to_str())?;
    if name.eq_ignore_ascii_case("empty-window") || name.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let mut chars = name.chars();
    let drive = chars.next()?.to_ascii_uppercase();
    if !drive.is_ascii_alphabetic() || chars.next()? != '-' {
        return None;
    }
    let parts = chars
        .as_str()
        .split('-')
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>();
    if parts.is_empty() {
        return None;
    }
    let root = PathBuf::from(format!("{drive}:\\"));
    // Cursor writes every `\` (and some other characters) as `-`, so a name can
    // read as more than one folder on the disk. Only one that exists is taken;
    // when two exist (`app\web` and `app-web`) none is guessed (FN-16), and the
    // transcript's own folder, when it says one, decides instead.
    let mut found = Vec::new();
    let mut probes = 0;
    decode_cursor_project_segments(&root, &parts, &mut found, &mut probes);
    only_sure_cursor_decode(found, probes)
}

/// The one folder a store name decodes to, or none when it can be two, or when the
/// look ran out of its budget: it may have stopped before a second folder the name
/// could also be, so even one found isn't sure, and none is guessed (CV-14).
fn only_sure_cursor_decode(mut found: Vec<PathBuf>, probes: usize) -> Option<PathBuf> {
    if found.len() == 1 && probes < CURSOR_DECODE_PROBES {
        found.pop()
    } else {
        None
    }
}

/// How many folders one store name may make Code Hangar look at.
const CURSOR_DECODE_PROBES: usize = 400;

/// Every folder `parts` can be rebuilt into below `base`, at most two (enough to
/// tell one from several). A `-` may stand for `\`, or inside a name for `-`,
/// and, for names of up to three parts, for `.`, `_` or a space too.
fn decode_cursor_project_segments(
    base: &Path,
    parts: &[&str],
    found: &mut Vec<PathBuf>,
    probes: &mut usize,
) {
    if found.len() >= 2 || *probes >= CURSOR_DECODE_PROBES {
        return;
    }
    if parts.is_empty() {
        *probes += 1;
        if discovery_metadata_directory_exists(base) {
            let decoded = canonical_or_original(base);
            if !found.contains(&decoded) {
                found.push(decoded);
            }
        }
        return;
    }
    for width in 1..=parts.len().min(6) {
        for segment in cursor_segment_spellings(&parts[..width]) {
            if found.len() >= 2 || *probes >= CURSOR_DECODE_PROBES {
                return;
            }
            let candidate = base.join(&segment);
            *probes += 1;
            if !discovery_metadata_directory_exists(&candidate) {
                continue;
            }
            decode_cursor_project_segments(&candidate, &parts[width..], found, probes);
        }
    }
}

/// The ways `parts` may have been one folder name before Cursor wrote it.
fn cursor_segment_spellings(parts: &[&str]) -> Vec<String> {
    if parts.len() == 1 || parts.len() > 3 {
        return vec![parts.join("-")];
    }
    let mut spellings = vec![parts[0].to_string()];
    for part in &parts[1..] {
        spellings = spellings
            .into_iter()
            .flat_map(|head| ["-", ".", "_", " "].map(|join| format!("{head}{join}{part}")))
            .collect();
    }
    spellings
}

fn estimate_dir(path: &Path) -> (Option<u64>, Option<u64>, bool) {
    #[cfg(test)]
    tests::EXPENSIVE_PROBES.with(|log| {
        log.borrow_mut()
            .push(format!("estimate:{}", display_path(path)))
    });
    let mut count = 0_u64;
    let mut bytes = 0_u64;
    let mut partial = false;
    let mut queue = VecDeque::from([(path.to_path_buf(), 0_usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        if discovery_cancelled() {
            partial = true;
            break;
        }
        if !discovery_directory_listable_now(&dir) {
            partial = true;
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if count >= ESTIMATE_MAX_ITEMS as u64 {
                partial = true;
                break;
            }
            let child = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                count = count.saturating_add(1);
                if depth < ESTIMATE_DEPTH && is_traversable_dir(&child) {
                    queue.push_back((child, depth + 1));
                } else if depth >= ESTIMATE_DEPTH {
                    partial = true;
                }
            } else if discovery_metadata_file_exists(&child) {
                let Ok(metadata) = fs::symlink_metadata(&child) else {
                    partial = true;
                    continue;
                };
                count = count.saturating_add(1);
                bytes = bytes.saturating_add(metadata.len());
            }
        }
        if partial && count >= ESTIMATE_MAX_ITEMS as u64 {
            break;
        }
    }
    (Some(count), Some(bytes), partial)
}

fn skip_dir(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    // Prune dependency, build-output, cache and toolchain folders during the
    // walk. These never contain the user's own projects (only vendored deps or
    // generated artifacts), so skipping them makes Deep Scan dramatically faster
    // and keeps vendored packages out of the discovered candidate list. We
    // deliberately do NOT prune generic container names like "packages", "bin"
    // or "src" because monorepos keep real sub-projects there.
    matches!(
        name.to_ascii_lowercase().as_str(),
        // Version control internals
        ".git"
            | ".svn"
            | ".hg"
            // JS/TS dependencies, build output and caches
            | "node_modules"
            | "bower_components"
            | ".next"
            | ".nuxt"
            | ".svelte-kit"
            | ".angular"
            | ".parcel-cache"
            | ".turbo"
            | ".yarn"
            | ".pnpm-store"
            // Python environments, vendored packages and tool caches
            | ".venv"
            | "venv"
            | "site-packages"
            | "dist-packages"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".tox"
            | ".nox"
            // Rust / Java / .NET / mobile build output and toolchains
            | "target"
            | ".gradle"
            | ".m2"
            | "obj"
            | "pods"
            // Generic build output, vendored deps and coverage/cache folders
            | "dist"
            | "build"
            | "vendor"
            | "coverage"
            | ".nyc_output"
            | ".terraform"
            | ".cache"
            // IDE and editor index/state
            | ".idea"
            | ".vs"
            // System / OS
            | "appdata"
            | "$recycle.bin"
            | "system volume information"
    ) || is_recycle_safety_folder_name(name)
}

/// Code Hangar's own hidden Recycle Bin safety folders
/// (`.codehangar-recycle-safety-<n>`, made next to a cleanup target while a
/// send runs). They hold second names of files being sent, never a project.
fn is_recycle_safety_folder_name(name: &str) -> bool {
    name.to_ascii_lowercase()
        .starts_with(".codehangar-recycle-safety")
}

fn is_probably_system_or_noise(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    if is_top_level_system_dir(path) {
        return true;
    }
    if let Some(home) = home_dir() {
        if same_path(path, &home) {
            return true;
        }
    }
    let components = path_components_lower(path);
    components.iter().any(|name| {
        matches!(
            name.as_str(),
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "$recycle.bin"
                | "system volume information"
                | ".system_generated"
                | "site-packages"
                | "dist-packages"
                | "node_modules"
                | "__pycache__"
                | "windowsapps"
                | "cacheddata"
                | "dist"
                | "build"
                | "outputs"
                | "uploads"
                | "vendor"
                | ".vendor"
        ) || name.starts_with("index.crates.io-")
            || is_recycle_safety_folder_name(name)
    }) || component_sequence_contains(&components, &["appdata", "local", "programs", "python"])
        || (components.iter().any(|name| name == "appdata") && !is_local_ai_state_folder(path))
        || component_sequence_contains(&components, &["appdata", "local", "temp"])
        || component_sequence_contains(&components, &["appdata", "local", "programs"])
        || component_sequence_contains(&components, &["appdata", "local", "microsoft", "winget"])
        || component_sequence_contains(&components, &["appdata", "roaming", "cursor", "cacheddata"])
        || component_sequence_contains(&components, &["pinokio", "envs"])
        || component_sequence_contains(&components, &[".cargo", "registry"])
        || component_sequence_contains(&components, &[".cargo", "git"])
        || component_sequence_contains(&components, &["cargo", "registry"])
        || component_sequence_contains(&components, &["cargo", "git"])
        || component_sequence_contains(&components, &["registry", "src"])
        || component_sequence_contains(&components, &[".gradle", "caches"])
        || component_sequence_contains(&components, &["pip", "cache"])
        || component_sequence_contains(&components, &[".gemini", "config", "plugins"])
        || component_sequence_contains(&components, &[".local", "bin"])
        || component_sequence_contains(&components, &[".lmstudio", "bin"])
        || components.last().map(String::as_str) == Some("bin")
        || components.last().map(String::as_str) == Some("src")
        || components.last().map(String::as_str) == Some("temp")
        || components.last().map(String::as_str) == Some("scripts")
            && !project_markers_in_dir(path).iter().any(|marker| {
                matches!(
                    marker.kind,
                    "agent_context" | "claude_context" | "gemini_context" | "skill_definition"
                )
            })
}

fn is_forbidden_candidate_path(path: &Path) -> bool {
    let components = path_components_lower(path);
    same_path(path, Path::new("C:\\pinokio"))
        // Installed applications can carry README files, package manifests and
        // even AI-tool metadata, but they are not user projects. Treat the
        // Windows-owned install roots as unconditional exclusions so a session
        // launched from an application's working directory cannot promote it.
        || is_system_owned_install_path(&components)
        // Pinokio (a launcher for local AI apps, not a discovery source) ships
        // bundled demos under `pinokio\prototype\…` (the `system\examples\*`
        // apps). A session that merely mentions one makes it look like a project
        // — but the user never created it. Apps installed under `pinokio\api\`
        // are not suggested on their own; a person can still add one by hand,
        // and a session that really worked in one still counts.
        || component_sequence_contains(&components, &["pinokio", "prototype"])
        || component_sequence_contains(&components, &["pinokio", "bin"])
        || component_sequence_contains(&components, &["pinokio", "cache"])
        || components.iter().any(|name| {
            // Vendored-package containers. Anything nested inside one is a
            // third-party dependency, never the user's own project — even when
            // the package ships its own README or manifest (a Python wheel under
            // site-packages, an npm package under node_modules, …). This is
            // unconditional on purpose: project identity inside these does not
            // promote them to a candidate.
            matches!(
                name.as_str(),
                "node_modules" | "site-packages" | "dist-packages" | "bower_components"
            )
        })
        || components
            .iter()
            .any(|name| name.starts_with("index.crates.io-"))
        || component_sequence_contains(&components, &["appdata", "local", "microsoft", "winget"])
        || component_sequence_contains(&components, &["appdata", "roaming", "npm", "node_modules"])
        || component_sequence_contains(&components, &[".cargo", "registry"])
        || component_sequence_contains(&components, &[".cargo", "git"])
        || component_sequence_contains(&components, &["cargo", "registry"])
        || component_sequence_contains(&components, &["cargo", "git"])
        || component_sequence_contains(&components, &["registry", "src"])
        || component_sequence_contains(&components, &[".gradle", "caches"])
        || component_sequence_contains(&components, &["pip", "cache"])
        || component_sequence_contains(&components, &[".codex", "skills", ".system"])
        || is_internal_ai_state_candidate_components(&components)
        || component_sequence_contains(&components, &[".gemini", "config", "plugins"])
        || (components.iter().any(|name| name == "skills")
            && components.iter().any(|name| name == "references"))
        || (components
            .iter()
            .any(|name| name == "local-agent-mode-sessions")
            && matches!(
                components.last().map(String::as_str),
                Some("outputs" | "uploads")
            ))
}

fn is_system_owned_install_path(components: &[String]) -> bool {
    matches!(
        components.first().map(String::as_str),
        Some("windows" | "program files" | "program files (x86)" | "programdata")
    ) || component_sequence_contains(components, &["appdata", "local", "programs"])
}

fn is_internal_ai_state_candidate_path(path: &Path) -> bool {
    is_internal_ai_state_candidate_components(&path_components_lower(path))
}

fn is_internal_ai_state_candidate_components(components: &[String]) -> bool {
    let Some(last) = components.last().map(String::as_str) else {
        return false;
    };
    matches!(
        last,
        ".codex" | ".claude" | ".cursor" | ".gemini" | ".hermes" | ".openclaw" | ".nemoclaw"
    ) || component_sequence_contains(components, &[".codex", "sessions"])
        || component_sequence_contains(components, &[".codex", "archived_sessions"])
        || component_sequence_contains(components, &[".claude", "projects"])
        || component_sequence_contains(components, &[".claude", "sessions"])
        || component_sequence_contains(components, &[".claude", "session-env"])
        || component_sequence_contains(components, &[".cursor", "projects"])
        || component_sequence_contains(components, &[".cursor", "agent-transcripts"])
        || component_sequence_contains(components, &["claude", "local-agent-mode-sessions"])
        || component_sequence_contains(components, &[".gemini", "antigravity"])
        || component_sequence_contains(components, &[".gemini", "antigravity-ide"])
        || component_sequence_contains(components, &[".gemini", "antigravity", "brain"])
        || component_sequence_contains(components, &[".gemini", "antigravity", "conversations"])
        || component_sequence_contains(components, &[".gemini", "antigravity", "scratch"])
        || component_sequence_contains(components, &[".gemini", "antigravity-ide", "brain"])
        || component_sequence_contains(components, &[".gemini", "antigravity-ide", "conversations"])
        || component_sequence_contains(components, &[".hermes", "sessions"])
        || component_sequence_contains(components, &[".hermes", "memories"])
        || component_sequence_contains(components, &[".hermes", "cache"])
        || component_sequence_contains(components, &[".hermes", "logs"])
        || component_sequence_contains(components, &[".hermes", "state-snapshots"])
        || component_sequence_contains(components, &[".openclaw", "sessions"])
        || component_sequence_contains(components, &[".openclaw", "memory"])
        || component_sequence_contains(components, &[".nemoclaw", "sessions"])
        || component_sequence_contains(components, &[".nemoclaw", "sandboxes"])
        || component_sequence_contains(components, &[".nemoclaw", "memory"])
}

fn is_broad_container_path(path: &Path) -> bool {
    if is_known_broad_container_path(path) {
        return true;
    }
    // Shallow folders without project identity are usually workspace/tools/data
    // containers. Explicit session cwd paths intentionally use only the narrower
    // known-container policy so markerless projects remain valid.
    match drive_root_depth(path) {
        Some(1) | Some(2) => !has_project_identity(path),
        _ => false,
    }
}

/// A folder too broad to be one project: a drive root, the profile, Desktop,
/// Documents, Downloads and the OneDrive roots. Public so the Viewer never
/// suggests adding one of them as a project.
pub fn is_known_broad_container_path(path: &Path) -> bool {
    if is_local_ai_state_folder(path) {
        return false;
    }
    let mut path_identity = None;
    if let Some(home) = home_dir() {
        for broad in [
            home.clone(),
            home.join("Desktop"),
            home.join("Documents"),
            home.join("Downloads"),
            home.join("OneDrive"),
            home.join("OneDrive").join("Documents"),
            home.join("OneDrive").join("Desktop"),
            home.join("OneDrive").join("Documents").join("AI"),
            home.join("OneDrive")
                .join("Documents")
                .join("AI")
                .join("Codex"),
            home.join("OneDrive")
                .join("Documents")
                .join("AI")
                .join("Antigravity"),
            home.join(".gemini").join("antigravity"),
            home.join("OneDrive")
                .join("Documents")
                .join("Claude")
                .join("Projects"),
        ] {
            if same_broad_folder(path, &broad, &mut path_identity) {
                return true;
            }
        }
    }
    drive_root_depth(path) == Some(0)
}

/// `same_path` for the fixed broad folders. It asked Windows for both folders'
/// identity on every comparison: some 30 disk checks per folder a note mentions,
/// most of the "Antigravity brain" scan time on the real machine (20 Nov). Now the
/// mentioned folder's identity is read once per call and each fixed folder's once
/// per scan (the scan's folder memo); the answer is the same.
fn same_broad_folder(
    path: &Path,
    broad: &Path,
    path_identity: &mut Option<Option<(String, String)>>,
) -> bool {
    let exact = |value: &Path| display_path(value).replace('/', "\\");
    if exact(path) == exact(broad) {
        return true;
    }
    let Some(left) = path_identity
        .get_or_insert_with(|| direct_local_path_identity(path))
        .clone()
    else {
        return false;
    };
    let right = memoized_folder_fact(
        broad,
        |facts| facts.broad_identity.clone(),
        |facts, identity| facts.broad_identity = Some(identity),
        || direct_local_path_identity(broad),
    );
    right.is_some_and(|right| right == left)
}

/// Number of path components below the drive root: `C:\` = 0, `C:\Tools` = 1,
/// `C:\Tools\Sub` = 2. `None` when the path is not an absolute drive-rooted path
/// (relative, UNC, or WSL share), so such paths are treated as "not shallow".
fn drive_root_depth(path: &Path) -> Option<usize> {
    let mut components = path.components();
    let Some(Component::Prefix(_)) = components.next() else {
        return None;
    };
    let Some(Component::RootDir) = components.next() else {
        return None;
    };
    Some(
        components
            .filter(|component| matches!(component, Component::Normal(_)))
            .count(),
    )
}

fn path_components_lower(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

fn is_top_level_system_dir(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(_)) = components.next() else {
        return false;
    };
    let Some(Component::RootDir) = components.next() else {
        return false;
    };
    let Some(Component::Normal(name)) = components.next() else {
        return false;
    };
    if components.next().is_some() {
        return false;
    }
    matches!(
        name.to_string_lossy().to_ascii_lowercase().as_str(),
        "users" | "windows" | "program files" | "program files (x86)" | "programdata" | "amd"
    )
}

fn component_sequence_contains(components: &[String], sequence: &[&str]) -> bool {
    if sequence.is_empty() || components.len() < sequence.len() {
        return false;
    }
    components.windows(sequence.len()).any(|window| {
        window
            .iter()
            .map(String::as_str)
            .eq(sequence.iter().copied())
    })
}

fn quote_ident(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn candidate_key(path: &Path) -> String {
    // Existing direct-local objects deduplicate by their native identity. This
    // preserves the useful alias collapse on ordinary Windows volumes without
    // conflating two real entries in an NTFS case-sensitive directory. Missing
    // or untrusted paths retain their exact normalized spelling: case folding is
    // never authority to merge future objects or metadata supplied paths.
    if let Some((volume, object)) = direct_local_path_identity(path) {
        return format!("native:{volume}:{object}");
    }
    format!(
        "exact:{}",
        display_path(&canonical_or_original(path)).replace('/', "\\")
    )
}

fn canonical_or_original(path: &Path) -> PathBuf {
    // Discovery keys are built on hot startup/list paths and often originate in
    // app registries. Filesystem canonicalization follows the final entry and can
    // therefore cross a junction or contact an arbitrary UNC share before a later
    // policy check rejects it. Keep this operation purely lexical; candidate_key
    // below normalizes separators while preserving spelling when native identity
    // cannot prove an alias, and unsafe aliases are rejected by the no-follow
    // existence checks before they can become candidates.
    PathBuf::from(display_path(path))
}

fn display_path(path: &Path) -> String {
    display_path_for_path(&path.to_string_lossy())
}

fn lexical_path_key(path: &Path) -> String {
    display_path(path)
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// True for a path managed by a Cloud Files provider, including custom OneDrive
/// roots advertised through the standard environment variables. This is a
/// metadata-only check: it never opens file content.
fn is_cloud_backed_path(path: &Path) -> bool {
    is_cloud_backed_path_with(path, |path| {
        hangar_fs::inspect_path_identity(path).reparse_kind
    })
}

fn is_cloud_backed_path_with(
    path: &Path,
    inspect_reparse_kind: impl FnOnce(&Path) -> Option<String>,
) -> bool {
    let path_key = lexical_path_key(path);
    let mut roots = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .into_iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    if let Some(home) = home_dir() {
        roots.push(home.join("OneDrive"));
    }
    if roots.into_iter().any(|root| {
        let root_key = lexical_path_key(&root);
        path_key == root_key || path_key.starts_with(&(root_key + "\\"))
    }) {
        // A configured/default OneDrive root is already enough to apply the
        // bounded-cloud policy. Do not stat it merely to rediscover that fact.
        return true;
    }

    // `inspect_path_identity` performs metadata I/O. Run it only after the same
    // preflight used by discovery sources, so a persisted generic UNC path, a
    // mapped remote drive, or an opted-out WSL path cannot become an implicit
    // startup connection while Code Hangar classifies known folders.
    discovery_metadata_probe_allowed(path)
        && matches!(
            inspect_reparse_kind(path).as_deref(),
            Some("cloud_local" | "cloud_placeholder")
        )
}

fn same_path(a: &Path, b: &Path) -> bool {
    let exact = |path: &Path| display_path(path).replace('/', "\\");
    if exact(a) == exact(b) {
        return true;
    }
    matches!(
        (direct_local_path_identity(a), direct_local_path_identity(b)),
        (Some(left), Some(right)) if left == right
    )
}

fn is_child_of(child: &Path, parent: &Path) -> bool {
    if same_path(child, parent) {
        return false;
    }

    // When the child exists, prove ancestry by comparing each direct-local
    // ancestor's volume/object identity with the registered root. A lexical
    // prefix is insufficient on case-sensitive NTFS and across junctions.
    if let Some(parent_identity) = direct_local_path_identity(parent) {
        if direct_local_path_identity(child).is_some() {
            let mut ancestor = child.parent();
            while let Some(path) = ancestor {
                if direct_local_path_identity(path)
                    .is_some_and(|identity| identity == parent_identity)
                {
                    return true;
                }
                ancestor = path.parent();
            }
            return false;
        }

        // A historical/missing linked path has no native identity to compare.
        // Exact case-preserving containment is the only safe fallback. If a
        // final object does exist but failed the local proof, fail closed.
        if discovery_metadata_probe_allowed(child) && fs::symlink_metadata(child).is_ok() {
            return false;
        }
    }

    exact_lexical_child_of(child, parent)
}

/// Registered project ids whose live root is the same direct-local object as
/// `path`, or a proved ancestor of it. Nested registered roots deliberately all
/// remain in the result; a caller authorizing a mixed/nested transcript can then
/// require every matching grant instead of selecting whichever root came first.
pub fn registered_project_ids_for_path(
    path: &Path,
    registered_roots: &[RegisteredRoot],
) -> Vec<i64> {
    registered_roots
        .iter()
        .filter(|root| same_path(path, &root.path) || is_child_of(path, &root.path))
        .filter_map(|root| root.project_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn direct_local_path_identity(path: &Path) -> Option<(String, String)> {
    // Identity comparison is also used by passive attribution/authorization.
    // It must never consume discovery's opted-in WSL exception: a comparison is
    // not a request to wake a distro, and generic UNC names must stay lexical.
    if !hangar_fs::local_metadata_probe_allowed(path) {
        return None;
    }
    let identity = hangar_fs::validate_local_content_path(path).ok()?;
    if identity.inaccessible || identity.is_symlink || identity.is_reparse {
        return None;
    }
    Some((identity.volume_id?, identity.inode_key?))
}

fn exact_lexical_child_of(child: &Path, parent: &Path) -> bool {
    let child = display_path(child).replace('/', "\\");
    let parent = display_path(parent).replace('/', "\\");
    child != parent && child.starts_with(&format!("{}\\", parent.trim_end_matches('\\')))
}

/// Whether a discovery source can contribute `session_path` links (a project a
/// local AI session has worked in). Folder-only sources just enumerate
/// directories and never carry session references.
fn source_carries_session_links(mode: SourceMode) -> bool {
    matches!(
        mode,
        SourceMode::TextMetadata
            | SourceMode::SqliteMetadata
            | SourceMode::OpenCodeState
            | SourceMode::CursorProjectTranscripts
            | SourceMode::HermesState
            | SourceMode::OpenClawState
    )
}

// What a folder search is doing right now, in plain words, so the app can say
// more than "Looking…" while it runs. Only the step name and the place's label
// are kept: never a file name or anything read from a conversation.
static DISCOVERY_STEP: Mutex<Option<String>> = Mutex::new(None);

fn set_discovery_step(step: Option<String>) {
    #[cfg(test)]
    if let Some(step) = step.as_ref() {
        tests::EXPENSIVE_PROBES.with(|log| log.borrow_mut().push(format!("step:{step}")));
    }
    if let Ok(mut current) = DISCOVERY_STEP.lock() {
        *current = step;
    }
}

/// The step a running Search a folder or drive is on, or `None` when idle.
pub fn current_discovery_step() -> Option<String> {
    DISCOVERY_STEP
        .lock()
        .ok()
        .and_then(|current| current.clone())
}

struct DiscoveryStepGuard;

impl Drop for DiscoveryStepGuard {
    fn drop(&mut self) {
        set_discovery_step(None);
    }
}

// While Search a folder or drive runs, the only projects and conversations that
// can reach the report are the ones inside the folder the person picked (the
// sweep below prunes everything else). The global session stores it reads still
// point at every project on the PC, and each of those used to be fully built
// first: a folder-size estimate (up to 2,000 entries), marker probes and a title
// read per conversation. On a real PC that made a search of three tiny folders
// take about a minute. The scope lets that per-project work stop at the door.
// Checks are lexical, exactly like the final prune, so the result is unchanged.
thread_local! {
    static DISCOVERY_SCOPE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

struct DiscoveryScopeGuard {
    previous: Option<PathBuf>,
    previous_quick: Option<QuickScope>,
}

impl DiscoveryScopeGuard {
    fn enter(root: &Path) -> Self {
        let previous = DISCOVERY_SCOPE.with(|scope| scope.borrow_mut().replace(root.to_path_buf()));
        let quick = Some(QuickScope::new(root));
        #[cfg(test)]
        let quick = quick.filter(|_| !tests::QUICK_SCOPE_OFF.with(std::cell::Cell::get));
        let previous_quick = QUICK_SCOPE
            .with(|quick_scope| std::mem::replace(&mut *quick_scope.borrow_mut(), quick));
        Self {
            previous,
            previous_quick,
        }
    }
}

impl Drop for DiscoveryScopeGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        DISCOVERY_SCOPE.with(|scope| *scope.borrow_mut() = previous);
        let previous_quick = self.previous_quick.take();
        QUICK_SCOPE.with(|quick| *quick.borrow_mut() = previous_quick);
    }
}

/// The person's Stop for one Find all my projects run. Discovery only reads, so
/// stopping loses nothing: the run checks the flag between sources, between the
/// files and folders of a source and between registries, and a stopped run
/// returns no report at all (never a half-read one that could look complete).
#[derive(Debug, Clone, Default)]
pub struct DiscoveryCancel {
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Tests only: trips the flag on the Nth check, so "stopped mid-run" is exact.
    #[cfg(test)]
    trip_after: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

impl DiscoveryCancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        #[cfg(test)]
        if let Some(remaining) = self.trip_after.as_ref() {
            let left = remaining.load(std::sync::atomic::Ordering::SeqCst);
            if left == 0 {
                self.cancel();
            } else {
                remaining.store(left - 1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        self.flag.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    fn tripping_after(checks: usize) -> Self {
        Self {
            trip_after: Some(std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(
                checks,
            ))),
            ..Self::default()
        }
    }
}

// The Stop of the run on this thread, if it has one. Discovery runs on one
// thread, so the deep loops can ask without every function carrying the token.
thread_local! {
    static DISCOVERY_CANCEL: std::cell::RefCell<Option<DiscoveryCancel>> =
        const { std::cell::RefCell::new(None) };
}

struct DiscoveryCancelGuard {
    previous: Option<DiscoveryCancel>,
}

impl DiscoveryCancelGuard {
    fn enter(cancel: &DiscoveryCancel) -> Self {
        let previous = DISCOVERY_CANCEL.with(|slot| slot.borrow_mut().replace(cancel.clone()));
        Self { previous }
    }
}

impl Drop for DiscoveryCancelGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        DISCOVERY_CANCEL.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Whether the person pressed Stop on the run on this thread.
fn discovery_cancelled() -> bool {
    DISCOVERY_CANCEL.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(DiscoveryCancel::is_cancelled)
    })
}

/// Find all my projects with a Stop. `None` when the person stopped it: what was
/// read so far is dropped, so nothing half-read is shown or added.
/// The AI-conversation list only, with a Stop (Search inside files reads every
/// conversation, so it asks for all of them and must stop when the person does).
pub fn discover_session_inventory_until_cancelled(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
    cancel: &DiscoveryCancel,
) -> Option<ProjectDiscoveryReport> {
    discover_known_projects_with(
        registered_roots,
        options,
        true,
        discovery_sources,
        add_all_registry_projects,
        cancel,
    )
}

pub fn discover_known_projects_until_cancelled(
    registered_roots: &[RegisteredRoot],
    options: DiscoveryOptions,
    cancel: &DiscoveryCancel,
) -> Option<ProjectDiscoveryReport> {
    discover_known_projects_with(
        registered_roots,
        options,
        false,
        discovery_sources,
        add_all_registry_projects,
        cancel,
    )
}

// One discovery scan's memo of the folder facts that cost disk access: whether a
// folder exists and which project markers it holds. Each probe re-proves every
// ancestor folder (hangar-fs refuses links and junctions anywhere on the way), and
// deciding whether a folder is a project takes ~28 of them. Thousands of session
// files point at the same few folders, so the same proofs used to repeat per file:
// on the real machine that made the 1,133-rollout Codex scan take 10-16 s under
// load against its 12 s budget. Metadata only: file contents are still opened
// through hangar-fs's own checks every time. `ScanFolderMemo::enter` installs it
// for one scan and it is dropped when that scan ends, so a folder created or
// removed later is seen by the next scan; nothing is shared between scans or
// threads. Without it, every check runs exactly as before. A folder walk, which
// reaches each folder once, runs with it put aside (`ScanFolderMemo::suspend`), and
// the check right before a walk lists a folder never uses it.
thread_local! {
    static SCAN_FOLDER_MEMO: std::cell::RefCell<Option<HashMap<String, FolderFacts>>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug, Default, Clone)]
struct FolderFacts {
    directory_exists: Option<bool>,
    /// A fixed folder's Windows identity, for the "too broad" comparison only.
    broad_identity: Option<Option<(String, String)>>,
    /// Whether a folder mentioned in a note can be linked (`is_session_project_link_path`).
    mentioned_link: Option<bool>,
    markers: Option<Vec<ProjectMarker>>,
    project_identity: Option<bool>,
}

struct ScanFolderMemo {
    previous: Option<HashMap<String, FolderFacts>>,
}

impl ScanFolderMemo {
    fn enter() -> Self {
        let previous = SCAN_FOLDER_MEMO.with(|memo| memo.borrow_mut().replace(HashMap::new()));
        Self { previous }
    }

    /// Put the scan's memo aside until the guard drops, then bring it back as it was.
    fn suspend() -> Self {
        let previous = SCAN_FOLDER_MEMO.with(|memo| memo.borrow_mut().take());
        Self { previous }
    }
}

impl Drop for ScanFolderMemo {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SCAN_FOLDER_MEMO.with(|memo| *memo.borrow_mut() = previous);
    }
}

/// `compute` the fact once per folder per scan. The key keeps the folder's case
/// (a WSL folder can be case-sensitive) and folds only `/` into `\`. No borrow is
/// held while computing, so a fact may be built from other memoized facts.
fn memoized_folder_fact<T: Clone>(
    folder: &Path,
    read: impl Fn(&FolderFacts) -> Option<T>,
    write: impl FnOnce(&mut FolderFacts, T),
    compute: impl FnOnce() -> T,
) -> T {
    let key = SCAN_FOLDER_MEMO.with(|memo| {
        memo.borrow()
            .is_some()
            .then(|| display_path(folder).replace('/', "\\"))
    });
    let Some(key) = key else {
        return compute();
    };
    let cached = SCAN_FOLDER_MEMO.with(|memo| {
        memo.borrow()
            .as_ref()
            .and_then(|facts| facts.get(&key))
            .and_then(&read)
    });
    if let Some(value) = cached {
        return value;
    }
    let value = compute();
    SCAN_FOLDER_MEMO.with(|memo| {
        if let Some(facts) = memo.borrow_mut().as_mut() {
            write(facts.entry(key).or_default(), value.clone());
        }
    });
    value
}

/// True when a root-scoped search is running and `path` is not the searched
/// folder or inside it, so nothing about it can appear in the report.
fn outside_discovery_scope(path: &Path) -> bool {
    DISCOVERY_SCOPE.with(|scope| {
        scope.borrow().as_deref().is_some_and(|root| {
            let quick = QUICK_SCOPE.with(|quick| {
                quick
                    .borrow_mut()
                    .as_mut()
                    .and_then(|quick| quick.outside(path, &mut DiskScopeProbe))
            });
            quick.unwrap_or_else(|| !same_path(path, root) && !is_child_of(path, root))
        })
    })
}

// The full answer above (`same_path` / `is_child_of`) proves the path and every
// folder above it on disk, one native identity at a time, and each proof checks
// that folder's own ancestors again. A folder search asks it for every folder
// mentioned in every conversation of every AI app on the PC: on the real machine
// (26 Nov) that was ~15,000 questions at 1-3 ms each, about 33 of the 42 seconds a
// search of a 4-file folder took, and it pushed Antigravity's notes past their time
// limit. Nearly all of those proofs repeat: the same few folders sit above every
// mention. `QuickScope` makes the same comparison, step for step, but remembers each
// folder's proved identity for the rest of the search, and answers a path that is
// not on disk with one metadata call. It makes no assumption about how folders hang
// together (links, junctions, bind links, `subst`, short names): it compares exactly
// the identities the full answer compares.
thread_local! {
    static QUICK_SCOPE: std::cell::RefCell<Option<QuickScope>> =
        const { std::cell::RefCell::new(None) };
}

type NativeIdentity = (String, String);

/// The disk questions `QuickScope` asks; tests answer them from a table.
trait ScopeProbe {
    /// Exactly `direct_local_path_identity`.
    fn identity(&mut self, path: &Path) -> Option<NativeIdentity>;
    /// True only when `path` surely has no identity: it may not be probed locally
    /// (a network drive, a UNC path) or nothing is there at all.
    fn surely_has_no_identity(&mut self, path: &Path) -> bool;
}

struct DiskScopeProbe;

impl ScopeProbe for DiskScopeProbe {
    fn identity(&mut self, path: &Path) -> Option<NativeIdentity> {
        direct_local_path_identity(path)
    }

    fn surely_has_no_identity(&mut self, path: &Path) -> bool {
        // The identity proof inspects the path itself, so a path that isn't there
        // has none. Only "not found" counts; any other failure takes the proof.
        !hangar_fs::local_metadata_probe_allowed(path)
            || fs::symlink_metadata(path)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }
}

/// One root-scoped search's answer to "is this path outside the root?", equal to
/// `!same_path(path, root) && !is_child_of(path, root)`:
///
/// * A path that spells the root, or lexically sits under it, is left to the full
///   answer (`None`).
/// * Otherwise the lexical parts of both answers are false, so the result rests on
///   identities alone. Without an identity for the root, or for the path, the full
///   answer is outside. With both, the path is inside exactly when it or one of its
///   lexical ancestors has the root's identity, which is what `is_child_of` walks.
///
/// Only proved identities are remembered (for this search only, like the scan's
/// folder facts); a failed or missing answer is asked again next time.
struct QuickScope {
    root: PathBuf,
    root_identity: Option<NativeIdentity>,
    identities: HashMap<PathBuf, NativeIdentity>,
}

impl QuickScope {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            root_identity: None,
            identities: HashMap::new(),
        }
    }

    fn identity(&mut self, path: &Path, probe: &mut impl ScopeProbe) -> Option<NativeIdentity> {
        if let Some(known) = self.identities.get(path) {
            return Some(known.clone());
        }
        let found = probe.identity(path)?;
        self.identities.insert(path.to_path_buf(), found.clone());
        Some(found)
    }

    /// `Some(true)` outside, `Some(false)` inside, `None` for the full answer.
    fn outside(&mut self, path: &Path, probe: &mut impl ScopeProbe) -> Option<bool> {
        let exact = |path: &Path| display_path(path).replace('/', "\\");
        if exact(path) == exact(&self.root) || exact_lexical_child_of(path, &self.root) {
            return None;
        }
        let root_identity = match self.root_identity.clone() {
            Some(known) => known,
            None => {
                let Some(found) = probe.identity(&self.root.clone()) else {
                    return Some(true);
                };
                self.root_identity = Some(found.clone());
                found
            }
        };
        if probe.surely_has_no_identity(path) {
            return Some(true);
        }
        let Some(identity) = self.identity(path, probe) else {
            return Some(true);
        };
        if identity == root_identity {
            return Some(false);
        }
        let mut ancestor = path.parent();
        while let Some(folder) = ancestor {
            if self.identity(folder, probe).as_ref() == Some(&root_identity) {
                return Some(false);
            }
            ancestor = folder.parent();
        }
        Some(true)
    }
}

/// Cross-reference every session-carrying discovery source that lives *outside*
/// the scanned root, attaching `session_path` signals to folders inside the root
/// that a local AI session has actually worked in. Transcripts live in global
/// locations (~/.claude, ~/.codex, Cursor storage, …), so without this a deep
/// scan of a plain code directory links zero sessions and auto-adds nothing.
/// Anything the sweep surfaces outside the root is pruned afterwards.
fn cross_reference_global_sessions(
    root: &Path,
    sources: &[DiscoverySource],
    candidates: &mut BTreeMap<String, CandidateBuilder>,
    sessions: &mut BTreeMap<String, SessionBuilder>,
    searched_locations: &mut Vec<DiscoverySourceHit>,
    options: &DiscoveryOptions,
) {
    let sweep = sources
        .iter()
        .filter(|known_source| {
            source_carries_session_links(known_source.mode)
                // Sources inside the root were already swept by the in-root pass.
                && !same_path(&known_source.path, root)
                && !is_child_of(&known_source.path, root)
                && discovery_metadata_entry_exists(&known_source.path)
        })
        .collect::<Vec<_>>();
    let total = sweep.len();
    for (index, known_source) in sweep.into_iter().enumerate() {
        set_discovery_step(Some(format!(
            "Checking {} for work in this folder ({} of {total})",
            known_source.label,
            index + 1
        )));
        searched_locations.push(DiscoverySourceHit {
            scan_limited: false,
            conversations_may_be_missing: false,
            ran_out_of_time: false,
            source_kind: known_source.kind.to_string(),
            source_label: known_source.label.to_string(),
            path: display_path(&known_source.path),
            exists: true,
            detail: known_source.detail.clone(),
        });
        let source_started = Instant::now();
        let cut_off = scan_discovery_source(known_source, candidates, sessions);
        if std::env::var_os("CODEHANGAR_TIMING").is_some() {
            // A fixed source name from this file, never a path; a WSL source's
            // name carries the distro and user, so only its tool part is shown.
            let kind = known_source.kind.as_str();
            let shown = if kind.starts_with("wsl_") {
                kind.rsplit_once('_').map_or("wsl", |(_, tail)| tail)
            } else {
                kind
            };
            eprintln!(
                "[timing] folder search sweep {} {shown}: {} ms{}",
                index + 1,
                source_started.elapsed().as_millis(),
                if cut_off.is_some() { " (cut off)" } else { "" }
            );
        }
        record_cut_off(
            searched_locations.last_mut().unwrap(),
            known_source,
            cut_off,
            options,
        );
    }

    // The sweep also surfaces projects elsewhere on disk; keep only the scanned
    // folder itself and anything nested under it.
    candidates
        .retain(|_, builder| same_path(&builder.path, root) || is_child_of(&builder.path, root));
    sessions.retain(|_, builder| {
        same_path(&builder.path, root)
            || is_child_of(&builder.path, root)
            || builder
                .linked_project_paths
                .iter()
                .any(|path| same_path(path, root) || is_child_of(path, root))
    });
}

fn confidence_for_score(score: u64) -> &'static str {
    if score >= 24 {
        "High"
    } else if score >= 16 {
        "Medium"
    } else {
        "Low"
    }
}

fn confidence_for_total_score(score: u64) -> &'static str {
    if score >= 70 {
        "High"
    } else if score >= 35 {
        "Medium"
    } else {
        "Low"
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

fn home_dir() -> Option<PathBuf> {
    env_path("USERPROFILE").or_else(|| env_path("HOME"))
}

fn opencode_state_db_for_home(home: &Path) -> PathBuf {
    env_path("XDG_DATA_HOME")
        .unwrap_or_else(|| home.join(".local").join("share"))
        .join("opencode")
        .join("opencode.db")
}

/// Where OpenCode keeps its local project/session store on this machine, if a
/// home directory can be determined. Exposed so "remove this project from the
/// apps that track it" can reach the same store discovery reads from, rather
/// than re-deriving the path and risking the two drifting apart.
pub fn opencode_state_db() -> Option<PathBuf> {
    home_dir().map(|home| opencode_state_db_for_home(&home))
}

fn omp_sessions_dir_for_home(home: &Path) -> PathBuf {
    env_path("PI_CODING_AGENT_DIR")
        .unwrap_or_else(|| home.join(".omp").join("agent"))
        .join("sessions")
}

/// Fast, side-effect-free probe of known local tool data/configuration on this host.
/// A retained store can outlive an uninstall; this is not executable or activity
/// verification. No process is
/// spawned and WSL is never touched (WSL tools are opt-in, handled separately), so
/// this is safe to call at any time — including to drive the Deep Scan UI so it
/// lists only the tools actually present instead of a fixed roster.
pub fn detect_installed_apps() -> Vec<hangar_core::InstalledApp> {
    let home = home_dir();
    let appdata = env_path("APPDATA");
    let local_appdata = env_path("LOCALAPPDATA");
    let home_join = |seg: &str| home.as_ref().map(|h| h.join(seg));
    let app_join = |seg: &str| appdata.as_ref().map(|a| a.join(seg));
    let local_app_join = |seg: &str| local_appdata.as_ref().map(|a| a.join(seg));
    let any_exists = |paths: Vec<Option<PathBuf>>| {
        paths
            .into_iter()
            .flatten()
            .any(|path| discovery_metadata_entry_exists(&path))
    };
    // A switched-off app (RETIRED_APPS) is not even probed; it is dropped below.
    let app = |id: &str, label: &str, paths: Vec<Option<PathBuf>>| hangar_core::InstalledApp {
        id: id.to_string(),
        label: label.to_string(),
        present: !is_retired_app(id) && any_exists(paths),
    };
    let mut apps = vec![
        app(
            "opencode",
            "OpenCode",
            vec![
                env_path("XDG_DATA_HOME").map(|path| path.join("opencode").join("opencode.db")),
                home.as_ref().map(|h| {
                    h.join(".local")
                        .join("share")
                        .join("opencode")
                        .join("opencode.db")
                }),
                home.as_ref().map(|h| h.join(".config").join("opencode")),
                local_app_join(r"Programs\@opencode-aidesktop"),
            ],
        ),
        app(
            "omp",
            "Oh My Pi",
            vec![
                env_path("PI_CODING_AGENT_DIR"),
                home.as_ref()
                    .map(|h| h.join(".omp").join("agent").join("sessions")),
                local_app_join(r"omp\omp.exe"),
            ],
        ),
        app("claude", "Claude Code", vec![home_join(".claude")]),
        app("codex", "ChatGPT", vec![home_join(".codex")]),
        app("cursor", "Cursor", vec![app_join("Cursor")]),
        app(
            "antigravity",
            "Antigravity",
            vec![
                app_join("Antigravity"),
                app_join("Antigravity IDE"),
                home.as_ref().map(|h| h.join(".gemini").join("antigravity")),
            ],
        ),
        // Probe CLI-specific markers, not the bare `~/.gemini` dir: Antigravity
        // creates `~/.gemini/antigravity` + `~/.gemini/config` itself, so the bare
        // dir would report "Gemini CLI installed" to every Antigravity-only user.
        // The CLI writes `settings.json` on first run and `tmp/` for checkpoints.
        app(
            "gemini",
            "Gemini CLI",
            vec![
                home.as_ref()
                    .map(|h| h.join(".gemini").join("settings.json")),
                home.as_ref().map(|h| h.join(".gemini").join("tmp")),
            ],
        ),
        app(
            "windsurf",
            "Windsurf",
            vec![app_join("Windsurf"), app_join("Windsurf - Next")],
        ),
        app("openclaw", "OpenClaw", vec![home_join(".openclaw")]),
        app(
            "hermes",
            "Hermes / NemoClaw",
            vec![home_join(".hermes"), home_join(".nemoclaw")],
        ),
        app(
            "zed",
            "Zed",
            vec![
                home_join(".config/zed"),
                app_join("Zed"),
                local_app_join("Zed"),
            ],
        ),
    ];
    let mut editor_apps = editor_local_data_apps(appdata.as_deref());
    for app in &mut editor_apps {
        if app.id == "continue" {
            app.present |= any_exists(vec![home_join(".continue")]);
        } else if app.id == "roo" {
            app.present |= any_exists(vec![home_join(".roo")]);
        }
    }
    apps.extend(editor_apps);
    apps.retain(|app| !is_retired_app(&app.id));
    apps
}

#[cfg(test)]
mod tests {
    thread_local! {
        /// Expensive per-path work and progress steps seen by the current test
        /// thread (folder-size estimates, on-disk path probes, step names).
        pub(super) static EXPENSIVE_PROBES: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// Runs a folder search on this thread without the quick scope check.
        pub(super) static QUICK_SCOPE_OFF: std::cell::Cell<bool> =
            const { std::cell::Cell::new(false) };
    }
    use super::*;
    use tempfile::tempdir;

    /// Disk answers from a table: an identity per lower-cased path (aliases share
    /// one), and the paths with nothing at all there. Every identity asked is logged.
    struct TableProbe<'a> {
        identities: &'a [(&'a str, &'a str)],
        absent: &'a [&'a str],
        asked: Vec<String>,
    }

    fn table_key(path: &Path) -> String {
        display_path(path).replace('/', "\\").to_ascii_lowercase()
    }

    impl ScopeProbe for TableProbe<'_> {
        fn identity(&mut self, path: &Path) -> Option<NativeIdentity> {
            let key = table_key(path);
            self.asked.push(key.clone());
            self.identities
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, object)| ("volume".to_string(), object.to_string()))
        }

        fn surely_has_no_identity(&mut self, path: &Path) -> bool {
            let key = table_key(path);
            self.absent
                .iter()
                .any(|name| key == *name || key.starts_with(&format!("{name}\\")))
        }
    }

    #[test]
    fn quick_scope_check_gives_the_full_answer_for_aliases_and_bind_links() {
        let identities = [
            (r"c:\", "drive-c"),
            (r"c:\top", "top"),
            (r"c:\top\proj", "proj"),
            (r"c:\top\proj\src", "src"),
            // The root's short 8.3 name and a trailing-dot spelling of it.
            (r"c:\top\synthe~1", "proj"),
            (r"c:\top\synthe~1\src", "src"),
            (r"c:\top\proj.", "proj"),
            (r"c:\top\proj.\src", "src"),
            // Bind links (no reparse point): one at the first differing name, one
            // deeper, one on another drive letter.
            (r"c:\virtual", "proj"),
            (r"c:\virtual\app", "app-1"),
            (r"c:\top\other", "other"),
            (r"c:\top\other\v", "proj"),
            (r"c:\top\other\v\app", "app-2"),
            (r"d:\", "drive-d"),
            (r"d:\virt", "proj"),
            (r"d:\virt\app", "app-3"),
            // `subst S: C:\Top`.
            (r"s:\", "top"),
            (r"s:\proj", "proj"),
            (r"s:\proj\src", "src"),
            // Plain folders elsewhere.
            (r"c:\top\other\x", "x"),
            (r"d:\top", "d-top"),
            (r"d:\top\proj", "d-proj"),
        ];
        let absent = [r"c:\top\missing", r"q:"];
        let mut probe = TableProbe {
            identities: &identities,
            absent: &absent,
            asked: Vec::new(),
        };
        let mut quick = QuickScope::new(Path::new(r"C:\Top\proj"));
        for spelled_under_root in [r"C:\Top\proj", r"C:\Top\proj\src", r"C:/Top/proj/src"] {
            assert_eq!(
                quick.outside(Path::new(spelled_under_root), &mut probe),
                None,
                "{spelled_under_root}"
            );
        }
        for inside in [
            r"c:\top\proj\src",
            r"C:\TOP\PROJ",
            r"C:\Top\SYNTHE~1\src",
            r"C:\Top\proj.\src",
            r"C:\Virtual\app",
            r"C:\Top\other\v\app",
            r"D:\virt\app",
            r"S:\proj\src",
        ] {
            assert_eq!(
                quick.outside(Path::new(inside), &mut probe),
                Some(false),
                "{inside}"
            );
        }
        for outside in [
            r"C:\Top\other\x",
            r"C:\Top\other",
            r"C:\Top",
            r"C:\",
            r"C:\Top\missing\x",
            r"C:\Top\cloud\x",
            r"D:\Top\proj",
            r"Q:\Top\proj",
            r"\\wsl$\Ubuntu\home\me\proj",
        ] {
            assert_eq!(
                quick.outside(Path::new(outside), &mut probe),
                Some(true),
                "{outside}"
            );
        }

        // Only proved identities are remembered: one with no answer is asked again.
        let asked = probe.asked.len();
        quick.outside(Path::new(r"C:\Top\other\x"), &mut probe);
        assert_eq!(probe.asked.len(), asked, "proved identities are asked once");
        quick.outside(Path::new(r"C:\Top\cloud\x"), &mut probe);
        assert_eq!(probe.asked, {
            let mut expected = probe.asked[..asked].to_vec();
            expected.push(r"c:\top\cloud\x".to_string());
            expected
        });

        // A root with no identity: the full answer is lexical, so anything not
        // spelled under it is outside, aliases included.
        let mut quick = QuickScope::new(Path::new(r"\\wsl$\Ubuntu\home\me\proj"));
        assert_eq!(
            quick.outside(Path::new(r"C:\Virtual\app"), &mut probe),
            Some(true)
        );
        assert_eq!(
            quick.outside(Path::new(r"\\wsl$\Ubuntu\home\me\proj\src"), &mut probe),
            None
        );
    }

    #[test]
    fn quick_scope_check_agrees_with_the_full_answer_on_disk() {
        let base = tempdir().unwrap();
        let root = base.path().join("Root Folder").join("synthetic-d4-project");
        let child = root.join("src").join("deep");
        let sibling = base.path().join("Root Folder").join("other-project");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(child.join("notes.md"), "x").unwrap();
        let root_text = display_path(&root);
        let child_text = display_path(&child);
        let sibling_text = display_path(&sibling);
        let lower_drive = {
            let mut text = child_text.clone();
            text[..1].make_ascii_lowercase();
            text
        };
        let mut paths = vec![
            root_text.clone(),
            child_text.clone(),
            format!("{child_text}\\notes.md"),
            child_text.to_ascii_uppercase(),
            child_text.to_ascii_lowercase(),
            lower_drive,
            child_text.replace('\\', "/"),
            format!("{child_text}\\"),
            child_text.replace('\\', "\\\\"),
            format!("{root_text}.\\src"),
            sibling_text.clone(),
            format!("{sibling_text}\\synthetic-d4-project"),
            display_path(base.path()),
            format!("{}\\no-such-folder\\x", display_path(base.path())),
            format!("{sibling_text}\\..\\synthetic-d4-project\\src"),
            format!(r"\\?\{child_text}"),
        ];
        if let Some(letter) = (b'D'..=b'Z').rev().map(char::from).find(|letter| {
            // Never touch a mapped network drive from a test: only a letter that
            // hangar-fs would probe locally is checked for being absent.
            let root = PathBuf::from(format!("{letter}:\\"));
            hangar_fs::local_metadata_probe_allowed(&root) && fs::symlink_metadata(&root).is_err()
        }) {
            paths.push(format!("{letter}:{}", &child_text[2..]));
        }
        // A junction onto the root: the full answer refuses links, so it is outside.
        let junction = base.path().join("link-to-root");
        let made_junction = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&root)
            .output()
            .is_ok_and(|output| output.status.success());
        if made_junction {
            paths.push(format!("{}\\src", display_path(&junction)));
        }

        {
            let _scope = DiscoveryScopeGuard::enter(&root);
            let full_outside = |path: &str| {
                !same_path(Path::new(path), &root) && !is_child_of(Path::new(path), &root)
            };
            let mut quick = QuickScope::new(&root);
            for path in &paths {
                let full = full_outside(path);
                if let Some(quick_says) = quick.outside(Path::new(path), &mut DiskScopeProbe) {
                    assert_eq!(quick_says, full, "quick and full answers differ for {path}");
                }
                assert_eq!(outside_discovery_scope(Path::new(path)), full, "{path}");
            }
            for inside in &paths[..10] {
                assert!(!full_outside(inside), "{inside} should be inside the root");
            }
            for outside in &paths[10..14] {
                assert_eq!(
                    quick.outside(Path::new(outside), &mut DiskScopeProbe),
                    Some(true),
                    "the quick check should settle {outside}"
                );
            }
            if made_junction {
                assert!(full_outside(&format!("{}\\src", display_path(&junction))));
            }
        }
        // The guard puts both back, so nothing leaks into the next search.
        assert!(QUICK_SCOPE.with(|quick| quick.borrow().is_none()));
        assert!(DISCOVERY_SCOPE.with(|scope| scope.borrow().is_none()));
        if made_junction {
            let _ = fs::remove_dir(&junction);
        }
    }

    /// Stores outside a searched folder that link into it in every spelling a
    /// conversation can carry, each spelling pointing at its own project.
    struct SpellingFixture {
        _dirs: Vec<tempfile::TempDir>,
        root: PathBuf,
        sources: Vec<DiscoverySource>,
    }

    const LINK_SPELLINGS: [&str; 8] = [
        "json-escaped",
        "forward-slash",
        "mixed-case",
        "file-uri",
        "wsl-mount",
        "body-mention",
        "claude-cwd",
        "sqlite-row",
    ];

    fn spelling_fixture() -> SpellingFixture {
        let base = tempdir_projectlike();
        // A space, so the `file:///` spelling really is percent-encoded.
        let root = base.path().join("my root");
        let project = |parent: &Path, name: &str| {
            let dir = parent.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("README.md"), format!("# {name}")).unwrap();
            fs::write(dir.join("package.json"), "{}").unwrap();
            dir
        };
        let projects = LINK_SPELLINGS
            .iter()
            .map(|name| (*name, project(&root, name)))
            .collect::<BTreeMap<_, _>>();
        let elsewhere = tempdir_projectlike();
        let outside = project(elsewhere.path(), "outside-project");
        let text = |name: &str| display_path(&projects[name]);
        let json = |path: &str| path.replace('\\', "\\\\");
        let forward = |path: &str| path.replace('\\', "/");

        let logs = tempdir().unwrap();
        let write = |file: &str, body: String| fs::write(logs.path().join(file), body).unwrap();
        write(
            "json-escaped.json",
            format!(
                "{{\"note\":\"worked in {}\"}}\n",
                json(&text("json-escaped"))
            ),
        );
        write(
            "forward-slash.json",
            format!("{{\"opened\":\"{}\"}}\n", forward(&text("forward-slash"))),
        );
        let mixed = text("mixed-case");
        write(
            "mixed-case.txt",
            format!(
                "Path: {}{}\n",
                mixed[..1].to_ascii_lowercase(),
                mixed[1..].to_ascii_uppercase()
            ),
        );
        let uri = text("file-uri");
        write(
            "file-uri.json",
            format!(
                "{{\"folder\":\"file:///{}%3A{}\"}}\n",
                uri[..1].to_ascii_lowercase(),
                forward(&uri[2..]).replace(' ', "%20")
            ),
        );
        let wsl = text("wsl-mount");
        write(
            "wsl-mount.txt",
            format!(
                "cd /mnt/{}{}\n",
                wsl[..1].to_ascii_lowercase(),
                forward(&wsl[2..])
            ),
        );
        // No recorded cwd: the link comes from a folder named in the text, next to
        // one outside the searched folder.
        write(
            "body-mention.log",
            format!(
                "edited {}\\README.md and {}\\README.md\n",
                text("body-mention"),
                display_path(&outside)
            ),
        );

        // Claude Code: `projects/<cwd with non-alphanumerics as '-'>/<id>.jsonl`.
        let claude = tempdir().unwrap();
        let cwd = text("claude-cwd");
        let encoded = cwd
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect::<String>();
        let store = claude.path().join("projects").join(encoded);
        fs::create_dir_all(&store).unwrap();
        fs::write(
            store.join("0b1c2d3e.jsonl"),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"sessionId\":\"0b1c2d3e\"}}\n",
                json(&cwd)
            ),
        )
        .unwrap();
        let outside_store = claude.path().join("projects").join("elsewhere");
        fs::create_dir_all(&outside_store).unwrap();
        fs::write(
            outside_store.join("9f8e7d6c.jsonl"),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"sessionId\":\"9f8e7d6c\"}}\n",
                json(&display_path(&outside))
            ),
        )
        .unwrap();

        // A SQLite store with the folder in a row.
        let sqlite_home = tempdir().unwrap();
        let db = sqlite_home.path().join("state.vscdb");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE ItemTable (key TEXT, value TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO ItemTable VALUES ('recent', ?1)",
            [format!(
                "{{\"folderUri\":\"file:///{}\"}}",
                forward(&text("sqlite-row")).replace(' ', "%20")
            )],
        )
        .unwrap();
        drop(conn);

        let sources = vec![
            DiscoverySource {
                kind: "claude_logs".to_string(),
                label: "Claude desktop logs".to_string(),
                path: logs.path().to_path_buf(),
                detail: None,
                mode: SourceMode::TextMetadata,
            },
            DiscoverySource {
                kind: "claude_code_projects".to_string(),
                label: "Claude Code projects".to_string(),
                path: claude.path().join("projects"),
                detail: None,
                mode: SourceMode::TextMetadata,
            },
            DiscoverySource {
                kind: "vscode_global_state".to_string(),
                label: "VS Code global state".to_string(),
                path: db,
                detail: None,
                mode: SourceMode::SqliteMetadata,
            },
        ];
        SpellingFixture {
            _dirs: vec![base, elsewhere, logs, claude, sqlite_home],
            root,
            sources,
        }
    }

    /// The folder names inside `root` the report links to a conversation or store.
    fn linked_names_inside(report: &ProjectDiscoveryReport, root: &Path) -> BTreeSet<String> {
        report
            .candidates
            .iter()
            .filter(|candidate| {
                let path = Path::new(&candidate.path);
                (same_path(path, root) || is_child_of(path, root))
                    && candidate.signals.iter().any(|signal| {
                        matches!(signal.kind.as_str(), "session_path" | "sqlite_path")
                    })
            })
            .filter_map(|candidate| {
                Path::new(&candidate.path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_ascii_lowercase())
            })
            .collect()
    }

    /// Each conversation linked into `root`, with the links that land inside it.
    fn sessions_inside(
        report: &ProjectDiscoveryReport,
        root: &Path,
    ) -> BTreeMap<String, BTreeSet<String>> {
        report
            .sessions
            .iter()
            .filter_map(|session| {
                let links = session
                    .linked_project_paths
                    .iter()
                    .filter(|path| {
                        same_path(Path::new(path), root) || is_child_of(Path::new(path), root)
                    })
                    .map(|path| path.to_ascii_lowercase())
                    .collect::<BTreeSet<_>>();
                (!links.is_empty()).then(|| (session.path.to_ascii_lowercase(), links))
            })
            .collect()
    }

    #[test]
    fn folder_search_still_links_every_spelling_of_a_folder_inside_it() {
        let fixture = spelling_fixture();
        let report = discover_projects_in_root_with_source_provider(
            &fixture.root,
            &[],
            DiscoveryOptions::default(),
            || fixture.sources.clone(),
        );
        let linked = linked_names_inside(&report, &fixture.root);
        for name in LINK_SPELLINGS {
            assert!(linked.contains(name), "{name} lost: {linked:?}");
        }
        assert!(
            report
                .candidates
                .iter()
                .all(|candidate| !candidate.path.ends_with("outside-project")),
            "a folder outside the searched one reached the report"
        );
        assert!(sessions_inside(&report, &fixture.root)
            .keys()
            .any(|path| path.ends_with("0b1c2d3e.jsonl")));
    }

    #[test]
    fn folder_search_result_is_the_same_with_and_without_the_quick_scope_check() {
        let fixture = spelling_fixture();
        let run = |quick: bool| {
            QUICK_SCOPE_OFF.with(|off| off.set(!quick));
            let mut report = discover_projects_in_root_with_source_provider(
                &fixture.root,
                &[],
                DiscoveryOptions::default(),
                || fixture.sources.clone(),
            );
            QUICK_SCOPE_OFF.with(|off| off.set(false));
            report.duration_ms = 0;
            report
        };
        let with_quick = run(true);
        let without_quick = run(false);
        assert_eq!(with_quick, without_quick);
    }

    #[test]
    fn folder_search_matches_find_all_filtered_to_the_folder() {
        let fixture = spelling_fixture();
        let scoped = discover_projects_in_root_with_source_provider(
            &fixture.root,
            &[],
            DiscoveryOptions::default(),
            || fixture.sources.clone(),
        );
        let unscoped = discover_known_projects_with(
            &[],
            DiscoveryOptions::default(),
            false,
            || fixture.sources.clone(),
            |_| {},
            &DiscoveryCancel::new(),
        )
        .unwrap();
        assert_eq!(
            linked_names_inside(&scoped, &fixture.root),
            linked_names_inside(&unscoped, &fixture.root)
        );
        assert_eq!(
            sessions_inside(&scoped, &fixture.root),
            sessions_inside(&unscoped, &fixture.root)
        );
        // Find all also saw the folder outside, so the comparison is not empty-handed.
        assert!(unscoped
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("outside-project")));
    }

    fn real_data_is_required() -> bool {
        std::env::var("CODEHANGAR_REAL_DATA_REQUIRED").as_deref() == Ok("1")
    }

    fn skip_or_fail_missing_real_data(message: &str) {
        assert!(
            !real_data_is_required(),
            "CODEHANGAR_REAL_DATA_REQUIRED=1: {message}"
        );
        eprintln!("skipping: {message}");
    }

    /// Keep ignored diagnostics convenient when invoked by hand, while making the acceptance
    /// lane fail closed. Every test classified under `RealData` uses this macro for the concrete
    /// local source or result it needs; the PowerShell acceptance self-test pins that coverage.
    macro_rules! require_real_data {
        ($condition:expr, $message:expr $(,)?) => {
            if !($condition) {
                skip_or_fail_missing_real_data($message);
                return;
            }
        };
    }

    #[cfg(windows)]
    #[test]
    fn wsl_probe_uses_the_windows_system_program() {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

        let mut wide = vec![0u16; 32_768];
        let length = unsafe { GetSystemDirectoryW(wide.as_mut_ptr(), wide.len() as u32) } as usize;
        assert!(length > 0 && length < wide.len());
        let expected =
            PathBuf::from(std::ffi::OsString::from_wide(&wide[..length])).join("wsl.exe");
        if let Some(program) = windows_wsl_binary() {
            assert_eq!(program, expected);
            assert!(hangar_fs::validate_local_content_path(&program).is_ok());
        }
    }

    /// A temp dir that does NOT live under `…\AppData\Local\Temp` (the default
    /// `tempdir()` location, which `is_probably_system_or_noise` rejects). Rooted
    /// under the workspace `target` dir so a no-marker "project" folder created
    /// inside it is treated like a real on-disk project — needed to exercise the
    /// trust-only path where there is deliberately no marker file.
    /// A fixture folder discovery treats like any ordinary project folder.
    ///
    /// On Windows it lives at a fixed place at the root of this checkout's drive
    /// (`<drive>:\codehangar-tests\hangar-discovery`), never under TEMP, the
    /// profile or the checkout: those can sit under `AppData`, which discovery
    /// rightly treats as application state and never lists (the QA campaign
    /// builds from a source copy in `AppData\Local\Temp`).
    fn tempdir_projectlike() -> tempfile::TempDir {
        let base = projectlike_fixture_base();
        fs::create_dir_all(&base).expect("create project-like temp base");
        let metadata = fs::symlink_metadata(&base).expect("inspect project-like temp base");
        assert!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "the project-like temp base must be a plain folder: {}",
            base.display()
        );
        tempfile::TempDir::new_in(&base).expect("create project-like temp dir")
    }

    #[cfg(windows)]
    fn projectlike_fixture_base() -> PathBuf {
        let drive_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .last()
            .expect("the checkout has a drive root")
            .to_path_buf();
        drive_root.join("codehangar-tests").join("hangar-discovery")
    }

    #[cfg(not(windows))]
    fn projectlike_fixture_base() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
    }

    #[test]
    fn projectlike_fixtures_are_ordinary_project_folders() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("FixtureProject");
        fs::create_dir_all(&project).unwrap();
        assert!(
            !is_probably_system_or_noise(&project),
            "fixtures must not depend on where TEMP, the profile or the checkout live: {}",
            project.display()
        );
        assert!(!is_broad_container_path(&project));
    }

    #[test]
    fn progressive_transcript_limits_grow_and_full_removes_the_item_cap() {
        assert_eq!(
            progressive_transcript_item_limit(4_000, 768 * 1024, 768 * 1024, false),
            4_000
        );
        assert_eq!(
            progressive_transcript_item_limit(4_000, 768 * 1024, 1536 * 1024, false),
            8_000
        );
        assert_eq!(
            progressive_transcript_item_limit(4_000, 768 * 1024, 1, true),
            usize::MAX
        );
    }

    #[test]
    fn antigravity_registry_file_resolves_a_project_by_root() {
        let base = tempdir_projectlike();
        let home = base.path();
        let projects_dir = home.join(".gemini").join("config").join("projects");
        fs::create_dir_all(&projects_dir).unwrap();

        let project = home.join("work").join("my-proj");
        fs::create_dir_all(&project).unwrap();
        let other = home.join("work").join("other");
        fs::create_dir_all(&other).unwrap();

        let uri = |p: &Path| format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
        let registry_file = projects_dir.join("abc-123.json");
        fs::write(
            &registry_file,
            format!(
                r#"{{"name":"My Proj","projectResources":{{"resources":[{{"folderUri":"{}"}}]}}}}"#,
                uri(&project)
            ),
        )
        .unwrap();
        fs::write(
            projects_dir.join("def-456.json"),
            format!(
                r#"{{"projectResources":{{"resources":[{{"folderUri":"{}"}}]}}}}"#,
                uri(&other)
            ),
        )
        .unwrap();

        // The project's own registry file is found (the one to back up + delete).
        let found = antigravity_registry_file_for_root_in(home, &project);
        assert_eq!(
            found.and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("abc-123.json".to_string())
        );
        // A path with no registry entry resolves to nothing.
        assert!(
            antigravity_registry_file_for_root_in(home, &home.join("work").join("nope")).is_none()
        );
    }

    #[cfg(windows)]
    fn cursor_store_name_for_test(path: &Path) -> String {
        let mut drive = None;
        let mut parts = Vec::new();
        for component in path.components() {
            match component {
                Component::Prefix(prefix) => {
                    let value = prefix.as_os_str().to_string_lossy();
                    drive = value.chars().find(|ch| ch.is_ascii_alphabetic());
                }
                Component::Normal(value) => parts.push(value.to_string_lossy().to_string()),
                _ => {}
            }
        }
        format!(
            "{}-{}",
            drive.unwrap_or('C').to_ascii_uppercase(),
            parts.join("-")
        )
    }

    #[test]
    fn detects_project_markers_in_known_folder() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("demo-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Demo").unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();

        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known folder".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .find(|candidate| candidate.path.ends_with("demo-project"))
            .unwrap();
        assert_eq!(candidate.display_name, "demo-project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "agent_context"));
        assert_eq!(candidate.confidence, "High");
    }

    #[test]
    fn text_metadata_scan_reports_exhausted_budget_and_allows_retry() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("rollout-fixture.jsonl"), "{}").unwrap();
        let source = DiscoverySource {
            kind: "codex_sessions".into(),
            label: "Codex".into(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        assert_eq!(
            scan_text_metadata_source_with_limits(
                &source,
                &mut candidates,
                &mut sessions,
                Duration::ZERO,
                SOURCE_SCAN_MAX_FILES
            ),
            Some(CutOff::time(true)),
            "an unread rollout may be a conversation"
        );
        assert!(sessions.is_empty());
        assert_eq!(
            scan_text_metadata_source_with_limits(
                &source,
                &mut candidates,
                &mut sessions,
                Duration::from_secs(12),
                SOURCE_SCAN_MAX_FILES
            ),
            None
        );
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn marker_snapshot_is_shared_within_one_report_and_refreshed_for_the_next() {
        let dir = tempdir_projectlike();
        fs::write(dir.path().join("AGENTS.md"), "fixture").unwrap();
        let key = candidate_key(dir.path());
        let new_candidates = || {
            BTreeMap::from([(
                key.clone(),
                CandidateBuilder {
                    path: dir.path().to_path_buf(),
                    ..CandidateBuilder::default()
                },
            )])
        };
        let mut first = new_candidates();
        add_marker_signals(&mut first, dir.path());
        let first_signals = first[&key].signals.clone();
        let first_score = first[&key].score;
        fs::write(dir.path().join("package.json"), "{}").unwrap();
        add_marker_signals(&mut first, dir.path());
        assert_eq!(first[&key].signals, first_signals);
        assert_eq!(first[&key].score, first_score);
        let mut next = new_candidates();
        add_marker_signals(&mut next, dir.path());
        assert!(next[&key]
            .signals
            .iter()
            .any(|signal| signal.detail.as_deref() == Some("package.json")));
    }

    #[test]
    fn session_recovery_preserves_sessions_without_walking_general_folders() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "fixture").unwrap();
        let unrelated = dir.path().join("unrelated");
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(unrelated.join("AGENTS.md"), "fixture").unwrap();
        let rollout = dir.path().join("rollout-fixture.jsonl");
        fs::write(
            &rollout,
            serde_json::json!({
                "type": "session_meta", "payload": { "cwd": project }
            })
            .to_string(),
        )
        .unwrap();
        let sources = || {
            vec![
                DiscoverySource {
                    kind: "documents".into(),
                    label: "General folder".into(),
                    path: dir.path().to_path_buf(),
                    detail: None,
                    mode: SourceMode::KnownFolder,
                },
                DiscoverySource {
                    kind: "codex_sessions".into(),
                    label: "Codex".into(),
                    path: rollout.clone(),
                    detail: None,
                    mode: SourceMode::TextMetadata,
                },
            ]
        };
        let mut full_candidates = BTreeMap::new();
        let mut full_sessions = BTreeMap::new();
        scan_inventory_sources(
            sources(),
            &DiscoveryOptions::default(),
            false,
            &mut full_candidates,
            &mut full_sessions,
        );
        assert!(full_candidates.contains_key(&candidate_key(&unrelated)));
        let mut restored_candidates = BTreeMap::new();
        let mut restored_sessions = BTreeMap::new();
        let locations = scan_inventory_sources(
            sources(),
            &DiscoveryOptions::default(),
            true,
            &mut restored_candidates,
            &mut restored_sessions,
        );
        assert!(!restored_candidates.contains_key(&candidate_key(&unrelated)));
        assert!(restored_candidates.contains_key(&candidate_key(&project)));
        assert_eq!(restored_sessions.len(), 1);
        assert_eq!(
            serde_json::to_value(finalize_sessions(full_sessions, &[])).unwrap(),
            serde_json::to_value(finalize_sessions(restored_sessions, &[])).unwrap()
        );
        assert!(locations[0]
            .detail
            .as_ref()
            .unwrap()
            .contains("doesn't search whole folders"));
    }

    #[test]
    fn global_sources_never_add_broad_onedrive_folder_walks() {
        let kinds = discovery_sources()
            .into_iter()
            .filter(|source| source.mode == SourceMode::KnownFolder)
            .map(|source| source.kind)
            .collect::<Vec<_>>();
        assert!(!kinds.iter().any(|kind| kind.starts_with("onedrive_")));
    }

    #[test]
    fn paths_under_the_default_onedrive_root_are_cloud_backed_lexically() {
        let Some(home) = home_dir() else {
            return;
        };
        assert!(is_cloud_backed_path(
            &home.join("OneDrive").join("Projects").join("example")
        ));
    }

    #[test]
    fn global_discovery_drops_folder_marker_only_projects() {
        // A folder-marker scan walks into a plain repo that was never opened in
        // any AI app. It must NOT count as a project in global discovery — only
        // registry/session-backed folders do.
        let dir = tempdir().unwrap();
        let random = dir.path().join("random-clone");
        fs::create_dir_all(random.join(".git")).unwrap();
        fs::write(random.join("README.md"), "# r").unwrap();

        let source = DiscoverySource {
            kind: "documents".to_string(),
            label: "Documents".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);
        let random_builder = candidates
            .get(&candidate_key(&random))
            .expect("folder-marker scan should find the repo as a raw candidate");
        assert!(
            !candidate_is_deliberate_project(random_builder),
            "a folder-marker-only candidate must be dropped from global discovery"
        );

        // The same folder, once it is in an app registry, IS a deliberate project.
        let registry_source = DiscoverySource {
            kind: "app_project_registry".to_string(),
            label: "App project registry".to_string(),
            path: random.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        add_candidate(
            &mut candidates,
            &random,
            &registry_source,
            "app_project_registry",
            "Deliberately opened in a local AI app",
            None,
            44,
        );
        assert!(
            candidate_is_deliberate_project(candidates.get(&candidate_key(&random)).unwrap()),
            "a registry-listed candidate is a deliberate project"
        );
    }

    #[test]
    fn antigravity_conversation_only_folder_is_a_deliberate_project() {
        // A folder referenced ONLY by a local Antigravity conversation must surface in global
        // discovery. The live signal kind is "antigravity_conversation_path"; the allowlist once
        // held the dead kind "decoded_project_path", silently dropping conversation-only projects.
        let dir = tempdir().unwrap();
        let project = dir.path().join("ag-project");
        // Give the folder a real identity so add_candidate doesn't drop it as empty/noise; the
        // .git alone is NOT a deliberate signal (the folder-marker-only case), so this test still
        // proves it's the antigravity_conversation_path signal that makes it deliberate.
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::write(project.join("main.py"), "print(1)").unwrap();
        let source = DiscoverySource {
            kind: "gemini_antigravity_conversations".to_string(),
            label: "Antigravity conversations".to_string(),
            path: project.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        add_candidate(
            &mut candidates,
            &project,
            &source,
            "antigravity_conversation_path",
            "Mentioned in an Antigravity conversation",
            None,
            32,
        );
        assert!(
            candidate_is_deliberate_project(candidates.get(&candidate_key(&project)).unwrap()),
            "an antigravity-conversation-only folder must be a deliberate project"
        );
    }

    #[test]
    fn session_options_gate_loose_and_agent_sessions() {
        fn session(source_kind: &str, association: &str) -> SessionDiscoveryCandidate {
            SessionDiscoveryCandidate {
                path: format!("/tmp/{source_kind}"),
                display_name: source_kind.to_string(),
                source_kind: source_kind.to_string(),
                source_label: source_kind.to_string(),
                session_kind: "x".to_string(),
                confidence: "Medium".to_string(),
                linked_project_paths: Vec::new(),
                linked_registered_project_ids: Vec::new(),
                association: association.to_string(),
                modified_ms: None,
            }
        }
        let make = || {
            vec![
                session("claude_code_projects", "registered_project"), // project-linked
                session("codex_sessions", "loose_session"),            // loose, no project
                session("wsl_ubuntu_hermes_sessions", "loose_session"), // agent
            ]
        };

        // The default now includes loose sessions (so "sessions soltas" show out of
        // the box) but still gates agent sessions off.
        let defaults = DiscoveryOptions::default();
        assert!(defaults.include_loose_sessions);
        assert!(!defaults.include_agents);

        // Default (loose on, agents off): project-linked + loose codex survive; the
        // agent session is dropped.
        let mut s = make();
        filter_sessions_by_options(&mut s, &defaults);
        assert_eq!(s.len(), 2);
        assert!(s.iter().all(|x| !is_agent_session_kind(&x.source_kind)));
        assert!(s.iter().any(|x| x.association == "loose_session"));

        // Loose explicitly off, agents off: only the project-linked session survives.
        let mut s = make();
        filter_sessions_by_options(
            &mut s,
            &DiscoveryOptions {
                include_loose_sessions: false,
                include_agents: false,
                ..Default::default()
            },
        );
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].association, "registered_project");

        // Agents on, loose off: project-linked + the Hermes agent, but not the loose codex.
        let mut s = make();
        filter_sessions_by_options(
            &mut s,
            &DiscoveryOptions {
                include_loose_sessions: false,
                include_agents: true,
                ..Default::default()
            },
        );
        assert_eq!(s.len(), 2);
        assert!(s.iter().any(|x| is_agent_session_kind(&x.source_kind)));

        // Both on: everything.
        let mut s = make();
        filter_sessions_by_options(
            &mut s,
            &DiscoveryOptions {
                include_loose_sessions: true,
                include_agents: true,
                ..Default::default()
            },
        );
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn unlimited_session_inventory_does_not_drop_late_providers_at_candidate_limit() {
        let mut sessions = (0..500)
            .map(|index| format!("ChatGPT {index}"))
            .collect::<Vec<_>>();
        sessions.push("OpenCode".to_string());
        sessions.push("Oh My Pi".to_string());

        // The project-candidate cap is independent. Zero means the complete,
        // already-bounded local session inventory, so later providers survive.
        truncate_to_limit(&mut sessions, 0);
        assert_eq!(sessions.len(), 502);
        assert!(sessions.iter().any(|value| value == "OpenCode"));
        assert!(sessions.iter().any(|value| value == "Oh My Pi"));

        truncate_to_limit(&mut sessions, 500);
        assert_eq!(sessions.len(), 500);
    }

    #[test]
    fn finalize_sessions_deduplicates_same_visible_session() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let mut sessions = BTreeMap::new();
        for (idx, modified_ms) in [100_i64, 200_i64].into_iter().enumerate() {
            let mut linked_project_paths = BTreeSet::new();
            linked_project_paths.insert(project.clone());
            sessions.insert(
                format!("copy-{idx}"),
                SessionBuilder {
                    path: dir.path().join(format!("copy-{idx}.json")),
                    display_name: Some("local_same-session.json".to_string()),
                    source_kind: "claude_app_sessions".to_string(),
                    source_label: "Claude desktop conversations".to_string(),
                    session_kind: "Claude".to_string(),
                    linked_project_paths,
                    confidence: "High".to_string(),
                    modified_ms: Some(modified_ms),
                    wrapped_claude_session_id: None,
                },
            );
        }

        let out = finalize_sessions(sessions, &[]);

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].display_name, "local_same-session.json");
        assert_eq!(out[0].modified_ms, Some(200));
    }

    #[test]
    fn finalize_sessions_preserves_case_distinct_missing_project_links() {
        let mut sessions = BTreeMap::new();
        for (key, linked_path) in [
            ("upper", PathBuf::from(r"C:\Missing\Foo")),
            ("lower", PathBuf::from(r"C:\Missing\foo")),
        ] {
            sessions.insert(
                key.to_string(),
                SessionBuilder {
                    path: PathBuf::from(format!(r"C:\sessions\{key}.json")),
                    display_name: Some("Same visible title".to_string()),
                    source_kind: "claude_app_sessions".to_string(),
                    source_label: "Claude desktop conversations".to_string(),
                    session_kind: "Claude".to_string(),
                    linked_project_paths: BTreeSet::from([linked_path]),
                    confidence: "High".to_string(),
                    modified_ms: Some(1),
                    wrapped_claude_session_id: None,
                },
            );
        }

        let out = finalize_sessions(sessions, &[]);

        assert_eq!(out.len(), 2);
        assert_ne!(
            session_visible_identity_key(&out[0]),
            session_visible_identity_key(&out[1])
        );
    }

    #[test]
    fn finalize_sessions_prefers_hermes_state_db_over_the_index_copy() {
        let dir = tempdir().unwrap();
        let hermes_home = dir.path().join(".hermes");
        fs::create_dir_all(hermes_home.join("sessions")).unwrap();
        let mut sessions = BTreeMap::new();
        sessions.insert(
            "index".to_string(),
            SessionBuilder {
                path: source_file_with_fragment(
                    &hermes_home.join("sessions").join("sessions.json"),
                    "hermes-session=same-id",
                ),
                display_name: Some("Index label".to_string()),
                source_kind: "wsl_hermes_sessions".to_string(),
                source_label: "Hermes sessions".to_string(),
                session_kind: "Hermes/NemoClaw".to_string(),
                linked_project_paths: BTreeSet::new(),
                confidence: "Low".to_string(),
                modified_ms: Some(300),
                wrapped_claude_session_id: None,
            },
        );
        sessions.insert(
            "state".to_string(),
            SessionBuilder {
                path: source_file_with_fragment(
                    &hermes_home.join("state.db"),
                    "hermes-session=same-id",
                ),
                display_name: Some("Canonical conversation title".to_string()),
                source_kind: "wsl_hermes_state_sessions".to_string(),
                source_label: "Hermes conversation database".to_string(),
                session_kind: "Hermes/NemoClaw".to_string(),
                linked_project_paths: BTreeSet::new(),
                confidence: "Low".to_string(),
                modified_ms: Some(200),
                wrapped_claude_session_id: None,
            },
        );

        let out = finalize_sessions(sessions, &[]);

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].display_name, "Canonical conversation title");
        assert!(out[0].path.contains("state.db#hermes-session=same-id"));
    }

    #[test]
    fn extracts_existing_project_paths_from_session_text() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("from-session");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("package.json"), "{}").unwrap();
        let session = dir.path().join("session.jsonl");
        fs::write(
            &session,
            format!(
                "{{\"cwd\":\"{}\"}}",
                project.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "test_sessions".to_string(),
            label: "Test sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert!(candidate.path.ends_with("from-session"));
        assert!(candidate
            .source_kinds
            .contains(&"test_sessions".to_string()));
        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "unregistered_project_reference");
    }

    #[test]
    fn expands_hermes_sessions_json_into_individual_sessions() {
        let dir = tempdir().unwrap();
        let sessions_dir = dir.path().join(".hermes").join("sessions");
        fs::create_dir_all(&sessions_dir).unwrap();
        let project = dir.path().join("actual-project");
        let mentioned = dir.path().join("mentioned-project");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&mentioned).unwrap();
        fs::write(project.join("README.md"), "# Project").unwrap();
        fs::write(mentioned.join("README.md"), "# Mentioned").unwrap();
        fs::write(mentioned.join("AGENTS.md"), "local").unwrap();
        let sessions_file = sessions_dir.join("sessions.json");
        fs::write(
            &sessions_file,
            format!(
                r#"{{
                  "agent:one": {{
                    "session_key": "agent:one",
                    "session_id": "20260609_one",
                    "display_name": "Hermes One",
                    "platform": "discord",
                    "cwd": "{}",
                    "trace": "also read {}"
                  }},
                  "agent:two": {{
                    "session_key": "agent:two",
                    "session_id": "20260610_two",
                    "display_name": "Hermes Two",
                    "platform": "telegram"
                  }}
                }}"#,
                project.to_string_lossy().replace('\\', "\\\\"),
                mentioned.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "wsl_ubuntu_24_04_hermes_sessions".to_string(),
            label: "WSL Ubuntu-24.04 Hermes sessions".to_string(),
            path: sessions_dir,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 2);
        assert!(sessions
            .iter()
            .any(|session| session.display_name.contains("Hermes One · discord")));
        assert!(sessions
            .iter()
            .any(|session| session.display_name.contains("Hermes Two · telegram")));
        let paths = candidates
            .into_values()
            .map(finalize_candidate)
            .map(|candidate| candidate_key(Path::new(&candidate.path)))
            .collect::<BTreeSet<_>>();
        assert!(paths.contains(&candidate_key(&project)));
        assert!(
            !paths.contains(&candidate_key(&mentioned)),
            "Hermes session cwd is canonical; body traces must not create extra project links"
        );
    }

    #[test]
    fn explicit_skill_candidates_survive_global_visibility_filter() {
        let dir = tempdir().unwrap();
        let skill = dir.path().join(".cursor").join("skills").join("my-skill");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "# My local skill").unwrap();
        let source = DiscoverySource {
            kind: "cursor_skills".to_string(),
            label: "Cursor user skills".to_string(),
            path: dir.path().join(".cursor").join("skills"),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);
        let builder = candidates
            .get(&candidate_key(&skill))
            .expect("skill marker creates a candidate");

        assert!(candidate_is_visible_global_discovery_item(builder, true));
        assert!(!candidate_is_visible_global_discovery_item(builder, false));
        assert!(!candidate_is_deliberate_project(builder));
        assert_eq!(
            project_kind_for_candidate(&builder.path, &builder.signals),
            "technical_candidate"
        );
    }

    #[test]
    fn hermes_state_db_lists_individual_sessions_and_renders_their_messages() {
        let dir = tempdir().unwrap();
        let hermes_home = dir.path().join(".hermes");
        let project = dir.path().join("hermes-project");
        fs::create_dir_all(&hermes_home).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Hermes project").unwrap();
        let db_path = hermes_home.join("state.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
               id TEXT PRIMARY KEY, source TEXT NOT NULL, title TEXT, cwd TEXT,
               started_at REAL NOT NULL, ended_at REAL
             );
             CREATE TABLE messages (
               id INTEGER PRIMARY KEY, session_id TEXT NOT NULL, role TEXT NOT NULL,
               content TEXT, timestamp REAL NOT NULL, active INTEGER NOT NULL DEFAULT 1
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions(id, source, title, cwd, started_at, ended_at)
             VALUES (?1, 'telegram', 'Hermes planning chat', ?2, 1000, 2000)",
            rusqlite::params!["hermes-1234567890", project.to_string_lossy()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages(session_id, role, content, timestamp, active)
             VALUES ('hermes-1234567890', 'user', 'Plan the local project', 1001, 1),
                    ('hermes-1234567890', 'assistant', 'Local plan ready', 1002, 1),
                    ('hermes-1234567890', 'assistant', 'obsolete rewind', 1003, 0)",
            [],
        )
        .unwrap();
        drop(conn);
        let source = DiscoverySource {
            kind: "hermes_state_sessions".to_string(),
            label: "Hermes conversation database".to_string(),
            path: db_path.clone(),
            detail: None,
            mode: SourceMode::HermesState,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_hermes_state_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "Hermes planning chat");
        assert!(sessions[0]
            .path
            .contains("#hermes-session=hermes-1234567890"));
        assert_eq!(
            sessions[0].linked_project_paths,
            vec![display_path(&canonical_or_original(&project))]
        );
        let (transcript, truncated) =
            hermes_session_transcript(&db_path, "hermes-1234567890", 32 * 1024).unwrap();
        assert!(!truncated);
        assert!(transcript.contains("Plan the local project"));
        assert!(transcript.contains("Local plan ready"));
        assert!(!transcript.contains("obsolete rewind"));
    }

    #[test]
    fn openclaw_state_follows_agent_db_and_renders_agent_and_replay_transcripts() {
        let dir = tempdir().unwrap();
        let state_dir = dir.path().join(".openclaw").join("state");
        let project = dir.path().join("openclaw-project");
        fs::create_dir_all(&state_dir).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        let global_db = state_dir.join("openclaw.sqlite");
        let agent_db = state_dir.join("main-agent.sqlite");
        let unrelated_file = state_dir.join("not-a-session-db.txt");
        fs::write(&unrelated_file, "private unrelated text").unwrap();
        let global = Connection::open(&global_db).unwrap();
        global
            .execute_batch(
                "CREATE TABLE agent_databases (
                   agent_id TEXT NOT NULL, path TEXT NOT NULL, schema_version INTEGER NOT NULL,
                   last_seen_at INTEGER NOT NULL, size_bytes INTEGER
                 );
                 CREATE TABLE acp_replay_sessions (
                   session_id TEXT PRIMARY KEY, session_key TEXT NOT NULL, cwd TEXT NOT NULL,
                   complete INTEGER NOT NULL, created_at INTEGER NOT NULL,
                   updated_at INTEGER NOT NULL, next_seq INTEGER NOT NULL
                 );
                 CREATE TABLE acp_replay_events (
                   session_id TEXT NOT NULL, seq INTEGER NOT NULL, at INTEGER NOT NULL,
                   session_key TEXT NOT NULL, run_id TEXT, update_json TEXT NOT NULL
                 );",
            )
            .unwrap();
        global
            .execute(
                "INSERT INTO agent_databases(agent_id, path, schema_version, last_seen_at)
                 VALUES ('main', ?1, 1, 5000)",
                [agent_db.to_string_lossy().to_string()],
            )
            .unwrap();
        global
            .execute(
                "INSERT INTO agent_databases(agent_id, path, schema_version, last_seen_at)
                 VALUES ('invalid', ?1, 1, 5000)",
                [unrelated_file.to_string_lossy().to_string()],
            )
            .unwrap();
        global
            .execute(
                "INSERT INTO acp_replay_sessions
                 VALUES ('replay-1', 'agent:main:replay', ?1, 1, 3000, 4000, 2)",
                [project.to_string_lossy().to_string()],
            )
            .unwrap();
        global
            .execute(
                "INSERT INTO acp_replay_events
                 VALUES ('replay-1', 1, 3500, 'agent:main:replay', NULL, ?1)",
                [serde_json::json!({"role":"user","content":"Replay prompt"}).to_string()],
            )
            .unwrap();
        drop(global);

        let agent = Connection::open(&agent_db).unwrap();
        agent
            .execute_batch(
                "CREATE TABLE sessions (
                   session_id TEXT PRIMARY KEY, session_key TEXT, display_name TEXT,
                   updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE session_entries (
                   session_id TEXT PRIMARY KEY, session_key TEXT, entry_json TEXT,
                   updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE transcript_events (
                   session_id TEXT NOT NULL, seq INTEGER NOT NULL,
                   event_json TEXT NOT NULL, created_at INTEGER NOT NULL
                 );",
            )
            .unwrap();
        agent
            .execute(
                "INSERT INTO sessions VALUES ('session-1', 'agent:main:chat', 'OpenClaw planning', 6000)",
                [],
            )
            .unwrap();
        agent
            .execute(
                "INSERT INTO session_entries VALUES ('session-1', 'agent:main:chat', ?1, 6000)",
                [serde_json::json!({"cwd": project}).to_string()],
            )
            .unwrap();
        agent
            .execute(
                "INSERT INTO transcript_events VALUES ('session-1', 1, ?1, 6100)",
                [
                    serde_json::json!({"role":"assistant","content":"Agent transcript"})
                        .to_string(),
                ],
            )
            .unwrap();
        drop(agent);

        let source = DiscoverySource {
            kind: "openclaw_state_sessions".to_string(),
            label: "OpenClaw conversation database".to_string(),
            path: global_db.clone(),
            detail: None,
            mode: SourceMode::OpenClawState,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        assert_eq!(
            openclaw_agent_database_paths(&global_db),
            vec![canonical_or_original(&agent_db)]
        );
        scan_openclaw_state_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 2);
        assert!(sessions.iter().any(|session| {
            session.display_name == "OpenClaw planning"
                && session.path.contains("#openclaw-session=session-1")
        }));
        assert!(sessions
            .iter()
            .any(|session| session.path.contains("#openclaw-replay=replay-1")));
        assert!(candidates.contains_key(&candidate_key(&project)));
        let (agent_text, _) =
            openclaw_session_transcript(&agent_db, "openclaw-session=session-1", 32 * 1024)
                .unwrap();
        let (replay_text, _) =
            openclaw_session_transcript(&global_db, "openclaw-replay=replay-1", 32 * 1024).unwrap();
        assert!(agent_text.contains("Agent transcript"));
        assert!(replay_text.contains("Replay prompt"));
    }

    #[test]
    fn openclaw_legacy_index_prefers_the_session_transcript_file() {
        let dir = tempdir().unwrap();
        let sessions_dir = dir
            .path()
            .join(".openclaw")
            .join("agents")
            .join("main")
            .join("sessions");
        let project = dir.path().join("legacy-openclaw-project");
        fs::create_dir_all(&sessions_dir).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Legacy").unwrap();
        let index = sessions_dir.join("sessions.json");
        let transcript = sessions_dir.join("legacy-id.jsonl");
        fs::write(
            &index,
            serde_json::json!({
                "agent:main:chat": {
                    "sessionId": "legacy-id",
                    "displayName": "Legacy OpenClaw chat",
                    "cwd": project
                }
            })
            .to_string(),
        )
        .unwrap();
        fs::write(&transcript, "{\"role\":\"user\",\"content\":\"hello\"}\n").unwrap();
        let source = DiscoverySource {
            kind: "openclaw_home".to_string(),
            label: "OpenClaw local state".to_string(),
            path: dir.path().join(".openclaw"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_openclaw_sessions_file(&index, &source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "Legacy OpenClaw chat");
        assert_eq!(
            candidate_key(Path::new(&sessions[0].path)),
            candidate_key(&transcript)
        );
        assert_eq!(
            sessions[0].linked_project_paths,
            vec![display_path(&canonical_or_original(&project))]
        );
    }

    #[test]
    fn internal_ai_state_paths_are_not_promoted_as_projects() {
        let dir = tempdir().unwrap();
        let codex_home = dir.path().join(".codex");
        let cursor_project_store = dir.path().join(".cursor").join("projects").join("stored");
        let brain = dir
            .path()
            .join(".gemini")
            .join("antigravity")
            .join("brain")
            .join("task-id");
        let hermes_sessions = dir.path().join(".hermes").join("sessions");
        fs::create_dir_all(&codex_home).unwrap();
        fs::create_dir_all(&cursor_project_store).unwrap();
        fs::create_dir_all(&brain).unwrap();
        fs::create_dir_all(&hermes_sessions).unwrap();
        fs::write(codex_home.join("AGENTS.md"), "internal").unwrap();
        fs::write(cursor_project_store.join("README.md"), "internal").unwrap();
        fs::write(brain.join("README.md"), "internal").unwrap();
        fs::write(hermes_sessions.join("README.md"), "internal").unwrap();
        assert!(!is_meaningful_metadata_path(&codex_home));
        assert!(!is_meaningful_metadata_path(&cursor_project_store));
        assert!(!is_meaningful_metadata_path(&brain));
        assert!(!is_meaningful_metadata_path(&hermes_sessions));
    }

    #[test]
    fn session_links_ignore_internal_state_and_broad_containers() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("real-project");
        let cursor_store = dir.path().join(".cursor").join("projects").join("stored");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&cursor_store).unwrap();
        fs::write(project.join("README.md"), "# Project").unwrap();
        fs::write(cursor_store.join("README.md"), "# Internal").unwrap();

        assert!(is_session_project_link_path(&project, false));
        assert!(!is_session_project_link_path(&cursor_store, true));
        assert!(!is_session_project_link_path(Path::new("C:\\"), true));
    }

    #[test]
    fn support_metadata_files_do_not_become_session_rows() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("linked-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Project").unwrap();
        let audit = dir.path().join("audit.jsonl");
        let local_session = dir.path().join("local_123.json");
        let encoded = project.to_string_lossy().replace('\\', "\\\\");
        fs::write(&audit, format!("{{\"cwd\":\"{encoded}\"}}")).unwrap();
        fs::write(&local_session, format!("{{\"cwd\":\"{encoded}\"}}")).unwrap();
        let source = DiscoverySource {
            kind: "claude_local_agent_sessions".to_string(),
            label: "Claude agent conversations".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_metadata_file(&audit, &source, &mut candidates, &mut sessions);
        scan_metadata_file(&local_session, &source, &mut candidates, &mut sessions);

        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "local_123.json");
        assert!(candidates
            .into_values()
            .map(finalize_candidate)
            .any(|candidate| candidate.path.ends_with("linked-project")));
    }

    #[test]
    fn antigravity_frozen_brain_transcript_is_no_longer_listed_as_session() {
        let dir = tempdir().unwrap();
        let brain = dir
            .path()
            .join(".gemini")
            .join("antigravity")
            .join("brain")
            .join("task-id");
        let transcript = brain
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        let artifact = brain
            .join("artifacts")
            .join("implementation_plan.md.metadata.json");
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::create_dir_all(artifact.parent().unwrap()).unwrap();
        fs::write(&transcript, "{}").unwrap();
        fs::write(&artifact, "{}").unwrap();

        // The marker is still recognised structurally...
        assert!(is_antigravity_brain_session_marker_file(&transcript));
        assert!(!is_antigravity_brain_session_marker_file(&artifact));
        // ...but the frozen brain transcript is no longer surfaced as the chat:
        // the live `conversations/<uuid>.db` is now the source of truth.
        assert!(!should_list_session_file(
            &transcript,
            "gemini_antigravity_brain"
        ));
        assert!(!should_list_session_file(
            &artifact,
            "gemini_antigravity_brain"
        ));
    }

    #[test]
    fn antigravity_conversation_db_is_recognised_by_path_shape() {
        let convo = Path::new("C:\\Users\\me\\.gemini\\antigravity\\conversations\\abc.db");
        assert!(is_antigravity_conversation_db(convo));
        // Brain transcript and non-db siblings are not conversation databases.
        let brain = Path::new(
            "C:\\Users\\me\\.gemini\\antigravity\\brain\\t\\.system_generated\\logs\\transcript.jsonl",
        );
        assert!(!is_antigravity_conversation_db(brain));
        let pb = Path::new("C:\\Users\\me\\.gemini\\antigravity\\conversations\\abc.pb");
        assert!(!is_antigravity_conversation_db(pb));
    }

    #[test]
    fn oversized_session_files_are_listed_without_body_scan() {
        let dir = tempdir().unwrap();
        let conversation = dir.path().join("conversation.pb");
        fs::write(
            &conversation,
            vec![b'x'; (SOURCE_TEXT_METADATA_MAX_BYTES + 1) as usize],
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "gemini_antigravity_conversations".to_string(),
            label: "Antigravity conversations".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_metadata_file(&conversation, &source, &mut candidates, &mut sessions);

        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "loose_session");
        assert_eq!(sessions[0].display_name, "conversation.pb");
        assert!(candidates.is_empty());
    }

    /// CV-14: a look that used up its budget guesses nothing, even with one folder found.
    #[test]
    fn a_cursor_decode_that_ran_out_of_budget_guesses_nothing() {
        let one = || vec![PathBuf::from(r"C:\work\app-web")];
        assert_eq!(
            only_sure_cursor_decode(one(), 12),
            Some(PathBuf::from(r"C:\work\app-web"))
        );
        assert_eq!(only_sure_cursor_decode(one(), CURSOR_DECODE_PROBES), None);
        assert_eq!(only_sure_cursor_decode(Vec::new(), 3), None);
        let mut two = one();
        two.push(PathBuf::from(r"C:\work\app\web"));
        assert_eq!(only_sure_cursor_decode(two, 3), None);
    }

    /// FN-16: a Cursor store name that reads as two folders on the disk
    /// (`app\web` and `app-web`) picks neither; one that reads as one folder,
    /// whose name had a `.`, `_` or space Cursor wrote as `-`, is found.
    #[test]
    #[cfg(windows)]
    fn a_cursor_store_name_that_reads_as_two_folders_picks_neither() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("work");
        fs::create_dir_all(root.join("app").join("web")).unwrap();
        fs::create_dir_all(root.join("app-web")).unwrap();
        let store = dir
            .path()
            .join(cursor_store_name_for_test(&root.join("app-web")));
        assert_eq!(decode_cursor_project_store_dir(&store), None);
        fs::remove_dir_all(root.join("app")).unwrap();
        assert_eq!(
            decode_cursor_project_store_dir(&store),
            Some(canonical_or_original(&root.join("app-web")))
        );
        fs::create_dir_all(root.join("my.site")).unwrap();
        let dotted = dir
            .path()
            .join(cursor_store_name_for_test(&root.join("my-site")));
        assert_eq!(
            decode_cursor_project_store_dir(&dotted),
            Some(canonical_or_original(&root.join("my.site")))
        );
    }

    #[test]
    #[cfg(windows)]
    fn cursor_project_transcripts_link_to_registered_project() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("own-project");
        let sibling = dir.path().join("mentioned-sibling");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        fs::write(sibling.join("AGENTS.md"), "local").unwrap();
        let store = dir
            .path()
            .join(".cursor")
            .join("projects")
            .join(cursor_store_name_for_test(&project));
        let session_id = "81da9bd8-c4e3-49ee-9aa5-17645a72933a";
        let transcript = store
            .join("agent-transcripts")
            .join(session_id)
            .join(format!("{session_id}.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(
            &transcript,
            format!(
                "{{\"role\":\"user\",\"message\":\"read {}\"}}\n",
                sibling.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "cursor_project_transcripts".to_string(),
            label: "Cursor project conversations".to_string(),
            path: dir.path().join(".cursor").join("projects"),
            detail: None,
            mode: SourceMode::CursorProjectTranscripts,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_project_transcripts_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(
            sessions,
            &[RegisteredRoot {
                project_id: Some(42),
                path: project.clone(),
            }],
        );

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "registered_project");
        assert_eq!(sessions[0].linked_registered_project_ids, vec![42]);
        assert!(sessions[0].display_name.contains("own-project"));
        let paths = candidates
            .into_values()
            .map(finalize_candidate)
            .map(|candidate| candidate_key(Path::new(&candidate.path)))
            .collect::<BTreeSet<_>>();
        assert!(paths.contains(&candidate_key(&project)));
        assert!(
            !paths.contains(&candidate_key(&sibling)),
            "Cursor transcripts belong to the workspace store directory, not every path mentioned in the chat body"
        );
    }

    #[test]
    fn cursor_empty_window_transcript_is_loose_session() {
        let dir = tempdir().unwrap();
        let session_id = "60640902-8634-422c-bb15-0d65f7851cc7";
        let transcript = dir
            .path()
            .join(".cursor")
            .join("projects")
            .join("empty-window")
            .join("agent-transcripts")
            .join(session_id)
            .join(format!("{session_id}.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(&transcript, "{\"role\":\"user\",\"message\":\"loose\"}\n").unwrap();
        let source = DiscoverySource {
            kind: "cursor_project_transcripts".to_string(),
            label: "Cursor project conversations".to_string(),
            path: dir.path().join(".cursor").join("projects"),
            detail: None,
            mode: SourceMode::CursorProjectTranscripts,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_project_transcripts_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "loose_session");
        assert_eq!(sessions[0].display_name, "Cursor empty window · 60640902");
        assert!(candidates.is_empty());
    }

    #[test]
    fn embedded_external_dependency_prefers_project_container() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("project");
        let external = project.join(".external").join("downloaded-lib");
        fs::create_dir_all(&external).unwrap();
        fs::write(project.join("AGENTS.md"), "project").unwrap();
        fs::write(external.join("README.md"), "dependency").unwrap();

        let normalized = prefer_project_container_for_embedded_dependency(&external);
        assert_eq!(candidate_key(&normalized), candidate_key(&project));
    }

    #[test]
    fn skill_folders_are_classified_as_technical_candidates() {
        let dir = tempdir().unwrap();
        let skill = dir.path().join(".hermes").join("skills").join("demo-skill");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("README.md"), "# Skill").unwrap();
        fs::write(skill.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();

        let source = DiscoverySource {
            kind: "test_skills".to_string(),
            label: "Test skills".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_folder_source(
            &source,
            &mut candidates,
            FolderScanLimits {
                max_depth: DEEP_ROOT_DEPTH,
                max_dirs: DEEP_ROOT_MAX_DIRS,
                max_duration: None,
            },
            "deep_folder_marker",
            4,
            true,
        );

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .find(|candidate| candidate.path.ends_with("demo-skill"))
            .unwrap();
        assert_eq!(candidate.project_kind, "technical_candidate");
    }

    /// The two newest skill roots. Counted on one real machine before this was
    /// added: 27 skill folders under `.agents/skills` and 9 under
    /// `.copilot/skills`, none of which any source reached — they existed on
    /// disk and appeared nowhere in the app. Copilot's root is switched off since
    /// 27 Nov 2026 (RETIRED_APPS); both folders are still read as AI state.
    #[test]
    fn the_shared_and_copilot_skill_roots_are_reached_and_read_as_ai_state() {
        let dir = tempdir().unwrap();
        for tool in [".agents", ".copilot"] {
            let skills = dir.path().join(tool).join("skills");
            let skill = skills.join("demo-skill");
            fs::create_dir_all(&skill).unwrap();
            fs::write(skill.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();
            assert!(
                is_local_ai_state_folder(&skills),
                "{tool}/skills must be read as AI state"
            );
        }

        let mut sources = Vec::new();
        push_known_folder_if_dir(
            &mut sources,
            "shared_agent_skills",
            "Shared agent skills",
            dir.path().join(".agents").join("skills"),
        );
        push_known_folder_if_dir(
            &mut sources,
            "copilot_skills",
            "GitHub Copilot user skills",
            dir.path().join(".copilot").join("skills"),
        );
        // GitHub Copilot is switched off (RETIRED_APPS): only the shared root is
        // registered, even though `.copilot/skills` exists.
        let kinds: Vec<&str> = sources.iter().map(|source| source.kind.as_str()).collect();
        assert_eq!(kinds, ["shared_agent_skills"]);
        // It must pass the explicit-skill test, which is what keeps a skill
        // visible through the global candidate filter.
        assert!(sources.iter().all(is_explicit_skill_source));

        // A tool that is not installed is not offered.
        let mut absent = Vec::new();
        push_known_folder_if_dir(
            &mut absent,
            "copilot_skills",
            "GitHub Copilot user skills",
            dir.path().join(".not-installed").join("skills"),
        );
        assert!(absent.is_empty());
    }

    #[test]
    fn ignores_generic_dependency_paths_from_session_text() {
        let dir = tempdir().unwrap();
        let dependency = dir
            .path()
            .join("pinokio")
            .join("envs")
            .join("demo")
            .join("Lib")
            .join("site-packages")
            .join("pytest");
        let project = dir.path().join("real-project");
        fs::create_dir_all(&dependency).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        let session = dir.path().join("session.jsonl");
        fs::write(
            &session,
            format!(
                "{{\"cwd\":\"{}\",\"trace\":\"{}\"}}",
                dependency.to_string_lossy().replace('\\', "\\\\"),
                project.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "test_sessions".to_string(),
            label: "Test sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let paths = candidates
            .into_values()
            .map(|candidate| candidate_key(&candidate.path))
            .collect::<BTreeSet<_>>();

        assert!(paths.contains(&candidate_key(&project)));
        assert!(!paths.contains(&candidate_key(&dependency)));
    }

    #[test]
    fn generic_session_cwd_is_canonical_over_body_paths() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("real-project");
        let sibling = dir.path().join("mentioned-sibling");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        fs::write(sibling.join("AGENTS.md"), "local").unwrap();
        let session = dir.path().join("session.jsonl");
        fs::write(
            &session,
            format!(
                "{{\"cwd\":\"{}\",\"log\":\"read {}\"}}",
                project.to_string_lossy().replace('\\', "\\\\"),
                sibling.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "test_sessions".to_string(),
            label: "Test sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let paths = candidates
            .into_values()
            .map(|candidate| candidate_key(&candidate.path))
            .collect::<BTreeSet<_>>();
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "unregistered_project_reference");
        assert!(paths.contains(&candidate_key(&project)));
        assert!(
            !paths.contains(&candidate_key(&sibling)),
            "body path references must not smear one session across sibling projects"
        );
    }

    #[test]
    fn ignores_cargo_registry_crates_even_with_project_markers() {
        let dir = tempdir().unwrap();
        let registry_crate = dir
            .path()
            .join(".local")
            .join("cargo")
            .join("registry")
            .join("src")
            .join("index.crates.io-1949cf8c6b5b557f")
            .join("zerocopy-0.8.50");
        let project = dir.path().join("own-project");
        fs::create_dir_all(&registry_crate).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(
            registry_crate.join("Cargo.toml"),
            "[package]\nname='zerocopy'",
        )
        .unwrap();
        fs::write(registry_crate.join("README.md"), "# zerocopy").unwrap();
        fs::write(project.join("Cargo.toml"), "[package]\nname='own-project'").unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_folder_source(
            &source,
            &mut candidates,
            FolderScanLimits {
                max_depth: DEEP_ROOT_DEPTH,
                max_dirs: DEEP_ROOT_MAX_DIRS,
                max_duration: None,
            },
            "deep_folder_marker",
            4,
            true,
        );
        let paths = candidates
            .into_values()
            .map(|candidate| candidate_key(&candidate.path))
            .collect::<BTreeSet<_>>();

        assert!(paths.contains(&candidate_key(&project)));
        assert!(!paths.contains(&candidate_key(&registry_crate)));
    }

    #[test]
    fn ignores_site_packages_dependencies_even_with_project_markers() {
        // The exact false positive a live deep scan surfaced: a third-party
        // Python package that ships its own README/manifest, referenced by a
        // session log, must never be auto-added as one of the user's projects.
        let dir = tempdir().unwrap();
        let dependency = dir
            .path()
            .join(".venv")
            .join("Lib")
            .join("site-packages")
            .join("flask")
            .join("sansio");
        let project = dir.path().join("own-project");
        fs::create_dir_all(&dependency).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(dependency.join("__init__.py"), "# sansio").unwrap();
        fs::write(dependency.join("README.md"), "# flask.sansio").unwrap();
        fs::write(project.join("README.md"), "# Own").unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        let session = dir.path().join("session.jsonl");
        fs::write(
            &session,
            format!(
                "{{\"cwd\":\"{}\",\"ref\":\"{}\"}}",
                project.to_string_lossy().replace('\\', "\\\\"),
                dependency.to_string_lossy().replace('\\', "\\\\"),
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "test_sessions".to_string(),
            label: "Test sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let paths = candidates
            .into_values()
            .map(|candidate| candidate_key(&candidate.path))
            .collect::<BTreeSet<_>>();

        assert!(paths.contains(&candidate_key(&project)));
        assert!(
            !paths.contains(&candidate_key(&dependency)),
            "a site-packages dependency must never be a project candidate"
        );
    }

    #[test]
    fn codex_date_slug_folders_are_loose_sessions_not_projects() {
        // Date-prefixed component detection.
        assert!(is_date_prefixed_component("2026-04-21"));
        assert!(is_date_prefixed_component(
            "2026-04-21-i-want-to-use-these-commands"
        ));
        assert!(!is_date_prefixed_component("codehangar"));
        assert!(!is_date_prefixed_component("2026-4-1")); // not zero-padded ISO

        // Codex per-conversation scratch dirs are detected and rejected as
        // project candidates (they remain loose sessions elsewhere).
        let slug =
            Path::new(r"C:\Users\user\Documents\Codex\2026-04-21-i-want-to-use-these-commands");
        let dated = Path::new(r"C:\Users\user\Documents\codex\2026-04-23\some-slug");
        assert!(is_agent_scratch_path(slug));
        assert!(is_agent_scratch_path(dated));
        assert!(!is_session_project_link_path(slug, false));
        assert!(!is_session_project_link_path(dated, true));

        // A real project folder is unaffected. Use an on-disk fixture with a
        // project marker so the result does not depend on a developer-specific
        // path already existing on the machine running the test.
        let dir = tempdir_projectlike();
        let real = dir.path().join("CodeHangar");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("README.md"), "# CodeHangar").unwrap();
        assert!(!is_agent_scratch_path(&real));
        assert!(is_session_project_link_path(&real, true));
    }

    #[test]
    fn app_project_registries_yield_only_deliberate_projects() {
        let dir = tempdir_projectlike();
        let home = dir.path();

        // A real project (has a README → identity) and a per-conversation scratch
        // dir, both on disk.
        let real = home.join("CodeHangar");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("README.md"), "# real").unwrap();
        let scratch = home
            .join("Documents")
            .join("Codex")
            .join("2026-04-21-some-prompt");
        fs::create_dir_all(&scratch).unwrap();
        let oneoff = home.join("pics-oneoff");
        fs::create_dir_all(&oneoff).unwrap();

        // Claude registry (.claude.json projects map) lists the real project.
        let claude = serde_json::json!({
            "projects": { real.to_string_lossy(): {} },
            "other": "ignored",
        });
        fs::write(home.join(".claude.json"), claude.to_string()).unwrap();
        // A folder the user trusted in Codex that has NO marker file and is listed
        // by no other app — the "SubProjectA"/"SubProjectB" case. It must still
        // survive on the trust_level signal alone.
        let trusted_no_marker = home.join("subprojecta");
        fs::create_dir_all(&trusted_no_marker).unwrap();
        // An untrusted Codex cwd with no identity must NOT survive on its own.
        let untrusted = home.join("untrusted-oneoff");
        fs::create_dir_all(&untrusted).unwrap();
        // Codex registry ([projects.'…'] tables) lists real + scratch (both
        // trusted), the trusted no-marker folder, and an untrusted one-off.
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::write(
            home.join(".codex").join("config.toml"),
            format!(
                "model = \"x\"\n\
                 [projects.'{}']\ntrust_level = \"trusted\"\n\
                 [projects.'{}']\ntrust_level = \"trusted\"\n\
                 [projects.'{}']\ntrust_level = \"trusted\"\n\
                 [projects.'{}']\ntrust_level = \"untrusted\"\n",
                real.to_string_lossy(),
                scratch.to_string_lossy(),
                trusted_no_marker.to_string_lossy(),
                untrusted.to_string_lossy(),
            ),
        )
        .unwrap();

        let claude_paths = read_claude_project_registry(home);
        assert_eq!(claude_paths.len(), 1);
        assert!(claude_paths
            .iter()
            .any(|p| candidate_key(p) == candidate_key(&real)));

        let codex_paths = read_codex_project_registry(home);
        let codex_trusted = |target: &Path| {
            codex_paths
                .iter()
                .find(|(p, _)| candidate_key(p) == candidate_key(target))
                .map(|(_, trusted)| *trusted)
        };
        assert_eq!(codex_trusted(&real), Some(true));
        assert_eq!(codex_trusted(&scratch), Some(true));
        assert_eq!(codex_trusted(&trusted_no_marker), Some(true));
        assert_eq!(
            codex_trusted(&untrusted),
            Some(false),
            "trust_level = untrusted parses as not-deliberate"
        );

        // Classification: a real project (identity) is kept even when 1 app lists
        // it; a per-conversation scratch dir is rejected even when trusted; a
        // no-identity one-off listed by a single app with no trust is rejected.
        assert!(is_registry_project_path(&real, false, 1));
        assert!(!is_registry_project_path(&scratch, true, 1));
        assert!(!is_registry_project_path(&oneoff, false, 1));
        // Fix A: a trusted Codex folder with no marker still becomes a candidate
        // because trust flips `deliberate_workspace` to true.
        assert!(!is_registry_project_path(&trusted_no_marker, false, 1));
        assert!(is_registry_project_path(&trusted_no_marker, true, 1));
    }

    #[test]
    fn registry_candidates_appear_with_strong_signal() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let real = home.join("CodeHangar");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("README.md"), "# r").unwrap();
        let claude = serde_json::json!({ "projects": { real.to_string_lossy(): {} } });
        fs::write(home.join(".claude.json"), claude.to_string()).unwrap();

        let mut candidates = BTreeMap::new();
        add_registry_project_candidates(home, &[], None, &mut candidates);
        let finalized: Vec<_> = candidates.into_values().map(finalize_candidate).collect();
        let ch = finalized
            .iter()
            .find(|c| c.path.ends_with("CodeHangar"))
            .expect("registry project should be a candidate");
        assert!(ch
            .signals
            .iter()
            .any(|signal| signal.kind == "app_project_registry"));
    }

    #[test]
    fn trusted_codex_folder_without_marker_becomes_candidate() {
        // End-to-end: the "SubProjectA"/"SubProjectB" case. A folder that is ONLY
        // known via a trusted Codex `[projects.'…']` entry — no marker file, no
        // `.git`, not listed by any other app — must surface as an
        // app_project_registry candidate purely on the trust_level signal.
        let dir = tempdir_projectlike();
        let home = dir.path();
        let subprojecta = home.join("subprojecta");
        fs::create_dir_all(&subprojecta).unwrap();
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::write(
            home.join(".codex").join("config.toml"),
            format!(
                "[projects.'{}']\ntrust_level = \"trusted\"\n",
                subprojecta.to_string_lossy()
            ),
        )
        .unwrap();

        let mut candidates = BTreeMap::new();
        add_registry_project_candidates(home, &[], None, &mut candidates);
        let finalized: Vec<_> = candidates.into_values().map(finalize_candidate).collect();
        let cand = finalized
            .iter()
            .find(|c| candidate_key(Path::new(&c.path)) == candidate_key(&subprojecta))
            .expect("trusted Codex folder with no marker should be a candidate");
        assert!(cand
            .signals
            .iter()
            .any(|signal| signal.kind == "app_project_registry"));
    }

    /// Real-data verification for Fix A against the user's actual Codex config:
    /// the trusted, marker-less "SubProjectA" and "SubProjectB" folders must now
    /// read as trusted and pass `is_registry_project_path` on the trust signal alone.
    /// Ignored by default (machine-specific paths); run with
    /// `cargo test -p hangar-discovery -- --ignored real_codex_trusted_folders`.
    #[test]
    #[ignore = "depends on the local user's real Codex config.toml"]
    fn real_codex_trusted_folders_without_markers_pass_filter() {
        let home = home_dir();
        require_real_data!(home.is_some(), "the home directory is unavailable");
        let home = home.expect("home checked by require_real_data");
        let config = home.join(".codex").join("config.toml");
        require_real_data!(
            config.is_file(),
            "the real Codex config.toml is unavailable"
        );
        let entries = read_codex_project_registry(&home);
        for needle in ["subprojecta", "subprojectb"] {
            let found = entries.iter().find(|(p, _)| {
                p.file_name()
                    .map(|n| n.to_string_lossy().eq_ignore_ascii_case(needle))
                    .unwrap_or(false)
            });
            require_real_data!(
                found.is_some(),
                &format!("{needle} is absent from the real Codex registry"),
            );
            let (path, trusted) = found.expect("registry entry checked by require_real_data");
            assert!(*trusted, "{} should read as trusted", path.display());
            // Confirm the regression: no marker identity, single app, yet it must
            // survive purely because trust flips deliberate_workspace to true.
            require_real_data!(
                path.is_dir(),
                &format!("the real Codex registry path for {needle} is unavailable"),
            );
            assert!(
                !has_project_identity(path),
                "{} is expected to have no marker (the bug case)",
                path.display()
            );
            assert!(
                is_registry_project_path(path, true, 1),
                "{} must pass the filter on the trust signal",
                path.display()
            );
        }
    }

    #[test]
    fn cursor_workspace_registry_is_read() {
        let dir = tempdir().unwrap();
        let user = dir.path().join("User");
        let storage = user.join("workspaceStorage").join("abc123");
        fs::create_dir_all(&storage).unwrap();
        let project = dir.path().join("my-cursor-proj");
        fs::create_dir_all(&project).unwrap();

        // workspace.json `folder` is a file:// URI pointing at the opened folder.
        let uri = format!("file:///{}", project.to_string_lossy().replace('\\', "/"));
        fs::write(
            storage.join("workspace.json"),
            serde_json::json!({ "folder": uri }).to_string(),
        )
        .unwrap();

        let paths = read_vscode_workspace_registry(&user);
        assert!(
            paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&project)),
            "cursor workspace folder should be read, got {paths:?}"
        );
    }

    /// Build the `file:///<path>` URI shape Antigravity stores in its registry.
    #[cfg(test)]
    fn gemini_folder_uri(path: &Path) -> String {
        format!("file:///{}", path.to_string_lossy().replace('\\', "/"))
    }

    #[cfg(test)]
    fn write_gemini_project(
        gemini_home: &Path,
        file_stem: &str,
        name: &str,
        value: serde_json::Value,
    ) {
        let projects_dir = gemini_home.join(".gemini").join("config").join("projects");
        fs::create_dir_all(&projects_dir).unwrap();
        let mut doc = value;
        doc["name"] = serde_json::Value::String(name.to_string());
        fs::write(
            projects_dir.join(format!("{file_stem}.json")),
            doc.to_string(),
        )
        .unwrap();
    }

    #[test]
    fn gemini_registry_reads_folder_uri_and_skips_missing() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        // An existing root (like the real D:\Example) and a missing one (an offline
        // external drive). Only the existing dir should surface.
        let real = home.join("ExampleProj");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("README.md"), "# ExampleProj").unwrap();
        let missing = home.join("offline-G-drive-root");

        write_gemini_project(
            home,
            "exampleproj",
            "ExampleProj",
            serde_json::json!({
                "projectResources": {
                    "resources": [
                        { "folderUri": gemini_folder_uri(&real) },
                        { "folderUri": gemini_folder_uri(&missing) },
                    ]
                }
            }),
        );

        let paths = read_gemini_project_registry(home);
        assert!(
            paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&real)),
            "existing gemini project root should be read, got {paths:?}"
        );
        assert!(
            !paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&missing)),
            "a non-existent gemini project root must be skipped, got {paths:?}"
        );

        // End to end: it surfaces as a candidate carrying the deliberate registry
        // signal, exactly like the workspace.json reader's projects.
        let mut candidates = BTreeMap::new();
        add_registry_project_candidates(home, &[], None, &mut candidates);
        let finalized: Vec<_> = candidates.into_values().map(finalize_candidate).collect();
        let example = finalized
            .iter()
            .find(|c| c.path.ends_with("ExampleProj"))
            .expect("gemini registry project should be a candidate");
        assert!(example
            .signals
            .iter()
            .any(|signal| signal.kind == "app_project_registry"));
        assert!(
            !finalized
                .iter()
                .any(|c| c.path.ends_with("offline-G-drive-root")),
            "the offline root must not appear as a candidate"
        );
    }

    #[test]
    fn gemini_registry_reads_nested_git_folder_uri() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let real = home.join("Example");
        fs::create_dir_all(&real).unwrap();

        // The nested `gitFolder.folderUri` shape (vs. the bare `folderUri`).
        write_gemini_project(
            home,
            "example",
            "Example",
            serde_json::json!({
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": gemini_folder_uri(&real) } },
                    ]
                }
            }),
        );

        let paths = read_gemini_project_registry(home);
        assert!(
            paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&real)),
            "nested gitFolder.folderUri should be read, got {paths:?}"
        );
    }

    #[test]
    fn wsl_drive_mounts_translate_to_windows_drive_paths() {
        // /mnt/c/... is the Windows C: drive seen from inside WSL — translating it
        // back lets a WSL-side project dedup against the same project on Windows.
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new("/mnt/c/Work/CodeHangar")),
            PathBuf::from(r"C:\Work\CodeHangar")
        );
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new("/mnt/d/work")),
            PathBuf::from(r"D:\work")
        );
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new("/mnt/c")),
            PathBuf::from(r"C:\")
        );
    }

    #[test]
    fn wsl_home_paths_translate_to_unc_share() {
        // A project inside the distro filesystem is reached over the \\wsl.localhost
        // share (no sudo needed).
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new("/home/user/proj")),
            PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\home\user\proj")
        );
        // A non-single-letter "mount" segment is not a drive — keep it in the share.
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new("/mnt/wsl/foo")),
            PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\mnt\wsl\foo")
        );
        // An already-Windows path is left untouched.
        assert_eq!(
            translate_wsl_path("Ubuntu-24.04", Path::new(r"C:\already\win")),
            PathBuf::from(r"C:\already\win")
        );
        let source = DiscoverySource {
            kind: "wsl_ubuntu_24_04_user_hermes_state_sessions".to_string(),
            label: "Hermes".to_string(),
            path: PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\home\user\.hermes\state.db"),
            detail: None,
            mode: SourceMode::HermesState,
        };
        assert_eq!(
            session_path_for_source(&source, Path::new("/home/user/project")),
            PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\home\user\project")
        );
    }

    #[test]
    fn pinokio_bundled_examples_are_forbidden_but_installed_apps_are_not() {
        // Bundled demos a session merely mentions — never the user's projects.
        assert!(is_forbidden_candidate_path(Path::new(
            r"C:\pinokio\prototype\system\examples\flux-webui"
        )));
        assert!(is_forbidden_candidate_path(Path::new(
            r"C:\pinokio\prototype\system\python\new\static\app"
        )));
        // An app installed under `api\` is not forbidden: a person can still add
        // it by hand, and a session that really worked there still counts.
        assert!(!is_forbidden_candidate_path(Path::new(
            r"C:\pinokio\api\Frame-Pack.git"
        )));
    }

    #[test]
    fn pinokio_is_neither_a_discovery_source_nor_a_listed_ai_app() {
        // A one-click launcher for local AI apps, not an AI coding tool with
        // conversations: its app folders are never suggested as projects on their
        // own, and Deep Scan does not offer it as an installed AI app.
        for source in discovery_sources() {
            assert!(
                !source.kind.contains("pinokio"),
                "{} must not be a discovery source",
                source.kind
            );
            assert!(!source.label.to_lowercase().contains("pinokio"));
        }
        assert!(detect_installed_apps()
            .iter()
            .all(|app| app.id != "pinokio" && !app.label.contains("Pinokio")));
    }

    #[test]
    fn windows_install_roots_never_become_session_projects() {
        for path in [
            r"C:\Windows\System32",
            r"C:\Program Files\OpenVPN Connect",
            r"C:\Program Files (x86)\Vendor\Application",
            r"C:\ProgramData\Vendor\Application",
            r"C:\Users\user\AppData\Local\Programs\Vendor\Application",
        ] {
            let path = Path::new(path);
            assert!(is_forbidden_candidate_path(path), "{path:?}");
            assert!(!is_session_project_link_path(path, true), "{path:?}");
            assert!(!is_explicit_session_cwd_link_path(path), "{path:?}");
        }

        assert!(!is_forbidden_candidate_path(Path::new(
            r"C:\Work\Windows\SampleProject"
        )));
        assert!(is_explicit_session_cwd_link_path(Path::new(r"C:\RTX_MPC")));
    }

    #[test]
    fn container_backing_distros_are_skipped() {
        assert!(is_system_wsl_distro("docker-desktop"));
        assert!(is_system_wsl_distro("docker-desktop-data"));
        assert!(is_system_wsl_distro("Rancher-Desktop"));
        assert!(!is_system_wsl_distro("Ubuntu-24.04"));
        assert!(!is_system_wsl_distro("Debian"));
    }

    #[test]
    fn extracts_percent_encoded_file_uri_workspace_paths() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("project with space");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();

        let uri_path = project
            .to_string_lossy()
            .replace('\\', "/")
            .replace(':', "%3A")
            .replace(' ', "%20");
        let workspace = dir.path().join("workspace.json");
        fs::write(
            &workspace,
            format!("{{\"folder\":\"file:///{uri_path}\",\"recent\":\"file:\\/\\/{uri_path}\"}}"),
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "test_workspace_storage".to_string(),
            label: "Test workspace storage".to_string(),
            path: workspace,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert!(candidate.path.ends_with("project with space"));
        assert_eq!(candidate.project_kind, "ai_assisted_project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "session_path"));
    }

    #[test]
    fn extracts_wsl_mnt_paths_from_session_text() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("wsl-session-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("CLAUDE.md"), "local instructions").unwrap();

        let windows_path = project.to_string_lossy().replace('\\', "/");
        let drive_index = windows_path
            .find(":/")
            .expect("Windows tempdir should contain a drive prefix");
        let drive = windows_path[..drive_index].to_ascii_lowercase();
        let remainder = &windows_path[drive_index + 2..];
        let wsl_path = format!("/mnt/{drive}/{remainder}");
        let session = dir.path().join("session.jsonl");
        fs::write(&session, format!("{{\"cwd\":\"{wsl_path}\"}}")).unwrap();

        let source = DiscoverySource {
            kind: "test_wsl_sessions".to_string(),
            label: "Test WSL sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert!(candidate.path.ends_with("wsl-session-project"));
        assert_eq!(candidate.project_kind, "ai_assisted_project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "claude_context"));
    }

    #[test]
    fn extracts_project_paths_from_large_binary_metadata_tail() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("antigravity-tail-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("GEMINI.md"), "local").unwrap();
        let metadata = dir.path().join("conversation.pb");
        let mut bytes = vec![b'x'; SOURCE_FILE_BYTES + 1024];
        bytes.extend_from_slice(
            format!(" cwd={} ", project.to_string_lossy().replace('\\', "\\\\")).as_bytes(),
        );
        fs::write(&metadata, bytes).unwrap();

        let source = DiscoverySource {
            kind: "test_antigravity_pb".to_string(),
            label: "Test Antigravity pb".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert!(candidate.path.ends_with("antigravity-tail-project"));
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "gemini_context"));
    }

    #[test]
    fn extracts_project_paths_from_sqlite_files_inside_metadata_directory() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("sqlite-conversation-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# SQLite").unwrap();
        let db_path = dir.path().join("conversation.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("CREATE TABLE messages(body TEXT)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO messages(body) VALUES (?1)",
            [format!("working directory {}", project.to_string_lossy())],
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "test_antigravity_db".to_string(),
            label: "Test Antigravity db".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert!(candidate.path.ends_with("sqlite-conversation-project"));
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "sqlite_path"));
    }

    #[test]
    fn extracts_agent_report_project_and_conversation_folders_without_excluded_files() {
        let dir = tempdir().unwrap();
        let story = dir.path().join("ProjectAlpha");
        let training_a = dir.path().join("Example");
        let training_b = dir.path().join("DiscoExample").join("Downloads");
        let conversation_base = dir.path().join(".gemini").join("antigravity").join("brain");
        let internal = dir.path().join(".gemini").join("antigravity");
        fs::create_dir_all(&story).unwrap();
        fs::create_dir_all(&training_a).unwrap();
        fs::create_dir_all(&training_b).unwrap();
        fs::create_dir_all(&conversation_base).unwrap();
        fs::create_dir_all(&internal).unwrap();
        fs::write(story.join("GEMINI.md"), "local").unwrap();
        fs::write(training_a.join("README.md"), "# train").unwrap();
        fs::write(training_b.join("README.md"), "# old").unwrap();
        fs::write(internal.join("antigravity_state.pbtxt"), "state").unwrap();

        let report = format!(
            r#"Project folders
Nome do projecto: Project Alpha
Caminho absoluto da pasta do projecto: {} (incluindo a subpasta SubProjectA)
Nome do projecto: Project Beta
Caminhos absolutos das pastas do projecto: {} (incluindo ExampleProj e SubA) e {} (incluindo ExampleProj e SubB)
Conversation base folders linked to projects
Caminho absoluto da pasta-base das conversas: {}
Explicitly excluded
Ficheiro: {}
Motivo da exclusão: Ficheiro de configuração global do agente.
"#,
            story.display(),
            training_a.display(),
            training_b.display(),
            conversation_base.display(),
            internal.join("antigravity_state.pbtxt").display()
        );

        let paths = extract_existing_directories(&report)
            .into_iter()
            .map(|path| candidate_key(&path))
            .collect::<BTreeSet<_>>();

        assert!(paths.contains(&candidate_key(&story)));
        assert!(paths.contains(&candidate_key(&training_a)));
        assert!(paths.contains(&candidate_key(&training_b)));
        assert!(paths.contains(&candidate_key(&conversation_base)));
        assert!(!paths.contains(&candidate_key(&internal)));
    }

    #[test]
    fn extension_tasks_pair_only_exact_api_ui_siblings_and_preserve_project_links() {
        let dir = tempdir().unwrap();
        let task = dir
            .path()
            .join("Code/User/globalStorage/saoudrizwan.claude-dev/tasks/task-123");
        fs::create_dir_all(&task).unwrap();
        let ui = task.join("ui_messages.json");
        let api = task.join("api_conversation_history.json");
        fs::write(
            &ui,
            r#"[{"ts":1,"type":"say","say":"text","text":"Explain the sample module."}]"#,
        )
        .unwrap();
        fs::write(
            &api,
            r#"[{"role":"user","content":"Explain the sample module."}]"#,
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "vscode_cline_tasks".to_string(),
            label: "VS Code Cline task history".to_string(),
            path: task.parent().unwrap().parent().unwrap().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let project = dir.path().join("sample-project");
        fs::create_dir_all(&project).unwrap();
        for ui_first in [true, false] {
            let mut sessions = BTreeMap::new();
            if ui_first {
                add_session_candidate(&mut sessions, &ui, &source, &[]);
            }
            add_session_candidate(&mut sessions, &api, &source, std::slice::from_ref(&project));
            if !ui_first {
                add_session_candidate(&mut sessions, &ui, &source, &[]);
            }
            let result = finalize_sessions(sessions, &[]);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].display_name, "Explain the sample module.");
            assert_eq!(result[0].path, display_path(&ui));
            assert_eq!(
                result[0].linked_project_paths,
                vec![display_path(&canonical_or_original(&project))]
            );
            assert_eq!(result[0].session_kind, "Cline");
        }
    }

    #[test]
    fn roo_api_ui_pairs_keep_extension_identity_and_project_links_across_editors() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("sample-roo-project");
        fs::create_dir_all(&project).unwrap();
        for (editor, kind) in [
            ("Code", "vscode_roo_tasks"),
            ("Code - Insiders", "vscode_insiders_roo_tasks"),
            ("VSCodium", "vscodium_roo_tasks"),
        ] {
            let task = dir
                .path()
                .join(editor)
                .join("User/globalStorage/rooveterinaryinc.roo-cline/tasks/roo-paired-task");
            fs::create_dir_all(&task).unwrap();
            let ui = task.join("ui_messages.json");
            let api = task.join("api_conversation_history.json");
            fs::write(
                &ui,
                r#"[{"ts":1,"type":"say","say":"text","text":"Explain this Roo project."}]"#,
            )
            .unwrap();
            fs::write(
                &api,
                r#"[{"role":"user","content":"Explain this Roo project."}]"#,
            )
            .unwrap();
            let source = DiscoverySource {
                kind: kind.to_string(),
                label: "Roo Code task history".to_string(),
                path: task.parent().unwrap().parent().unwrap().to_path_buf(),
                detail: None,
                mode: SourceMode::TextMetadata,
            };
            for ui_first in [true, false] {
                let mut sessions = BTreeMap::new();
                if ui_first {
                    add_session_candidate(&mut sessions, &ui, &source, &[]);
                }
                add_session_candidate(&mut sessions, &api, &source, std::slice::from_ref(&project));
                if !ui_first {
                    add_session_candidate(&mut sessions, &ui, &source, &[]);
                }
                let result = finalize_sessions(sessions, &[]);
                assert_eq!(result.len(), 1, "{kind}; ui_first={ui_first}");
                assert_eq!(result[0].session_kind, "Roo Code");
                assert_eq!(result[0].path, display_path(&ui));
                assert_eq!(result[0].display_name, "Explain this Roo project.");
                assert_eq!(
                    result[0].linked_project_paths,
                    vec![display_path(&canonical_or_original(&project))]
                );
            }
        }
    }

    #[test]
    fn extension_task_title_preserves_json_escapes_and_pair_identity() {
        let dir = tempdir().unwrap();
        let task = dir
            .path()
            .join("Code/User/globalStorage/saoudrizwan.claude-dev/tasks/escaped-task");
        fs::create_dir_all(&task).unwrap();
        let ui = task.join("ui_messages.json");
        let api = task.join("api_conversation_history.json");
        let source = DiscoverySource {
            kind: "vscode_cline_tasks".to_string(),
            label: "Cline".to_string(),
            path: task.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        for title in [
            r#"Inspect C:\Projects\sample"#,
            r#"Inspect C:\test\new and say \"olá\"."#,
        ] {
            fs::write(
                &ui,
                serde_json::json!([{"ts": 1, "type": "say", "say": "text", "text": title}])
                    .to_string(),
            )
            .unwrap();
            fs::write(
                &api,
                serde_json::json!([{"role": "user", "content": title}]).to_string(),
            )
            .unwrap();
            assert_eq!(extension_ui_task_title(&task).as_deref(), Some(title));
            let mut sessions = BTreeMap::new();
            add_session_candidate(&mut sessions, &api, &source, &[]);
            add_session_candidate(&mut sessions, &ui, &source, &[]);
            let result = finalize_sessions(sessions, &[]);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].path, display_path(&ui));
            assert_eq!(result[0].display_name, title);
        }
    }

    #[test]
    fn extension_tasks_do_not_merge_different_ids_hosts_or_unreadable_ui() {
        let dir = tempdir().unwrap();
        let mut sessions = BTreeMap::new();
        for (editor, kind, id) in [
            ("Code", "vscode_roo_tasks", "task-1"),
            ("Code", "vscode_roo_tasks", "task-2"),
            ("Cursor", "cursor_roo_tasks", "task-1"),
        ] {
            let task = dir
                .path()
                .join(editor)
                .join("User/globalStorage/rooveterinaryinc.roo-cline/tasks")
                .join(id);
            fs::create_dir_all(&task).unwrap();
            let ui = task.join("ui_messages.json");
            fs::write(
                &ui,
                r#"[{"ts":1,"type":"say","say":"text","text":"Same task title."}]"#,
            )
            .unwrap();
            let source = DiscoverySource {
                kind: kind.to_string(),
                label: "Roo Code".to_string(),
                path: task.clone(),
                detail: None,
                mode: SourceMode::TextMetadata,
            };
            add_session_candidate(&mut sessions, &ui, &source, &[]);
        }
        assert_eq!(finalize_sessions(sessions, &[]).len(), 3);

        let task = dir
            .path()
            .join("Code/User/globalStorage/saoudrizwan.claude-dev/tasks/broken");
        fs::create_dir_all(&task).unwrap();
        let ui = task.join("ui_messages.json");
        let api = task.join("api_conversation_history.json");
        fs::write(&ui, "[{broken").unwrap();
        fs::write(
            &api,
            r#"[{"role":"user","content":"Recover this history."}]"#,
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "vscode_cline_tasks".to_string(),
            label: "Cline".to_string(),
            path: task.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut sessions = BTreeMap::new();
        add_session_candidate(&mut sessions, &ui, &source, &[]);
        add_session_candidate(&mut sessions, &api, &source, &[]);
        assert_eq!(finalize_sessions(sessions, &[]).len(), 2);
    }

    #[test]
    fn extension_tasks_exclude_sidecars_and_require_known_store_identity() {
        let base = Path::new("Code/User/globalStorage/saoudrizwan.claude-dev/tasks/task-1");
        assert!(should_list_session_file(
            &base.join("ui_messages.json"),
            "vscode_cline_tasks"
        ));
        assert!(should_list_session_file(
            &base.join("api_conversation_history.json"),
            "vscode_cline_tasks"
        ));
        for file in [
            "task_metadata.json",
            "settings.json",
            "context_history.json",
        ] {
            assert!(!should_list_session_file(
                &base.join(file),
                "vscode_cline_tasks"
            ));
        }
        assert!(
            extension_task_file_identity(&base.join("ui_messages.json"), "vscode_roo_tasks")
                .is_none()
        );
        assert!(extension_task_file_identity(
            Path::new("project/tasks/task-1/ui_messages.json"),
            "vscode_cline_tasks"
        )
        .is_none());
    }

    #[test]
    fn editor_extension_identity_wins_over_the_host_editor() {
        for host in [
            "vscode",
            "vscode_insiders",
            "cursor",
            "windsurf",
            "antigravity",
        ] {
            assert_eq!(
                session_kind_for_source(&format!("{host}_cline_tasks")),
                "Cline"
            );
            assert_eq!(
                session_kind_for_source(&format!("{host}_roo_tasks")),
                "Roo Code"
            );
            assert_eq!(
                session_kind_for_source(&format!("{host}_copilot_chat")),
                "GitHub Copilot"
            );
        }
        assert_eq!(session_kind_for_source("cursor_ide_chats"), "Cursor");
        assert_eq!(session_kind_for_source("claude_code_projects"), "Claude");
        for kind in [
            "gemini_antigravity_conversations",
            "gemini_antigravity_ide_brain",
            "antigravity_workspace_storage",
        ] {
            assert_eq!(session_kind_for_source(kind), "Antigravity", "{kind}");
        }
    }

    /// A WSL source is named after its own app, never after the distro or user
    /// segment of its kind: a WSL user called `roo`, `cline`, `continue`, `zed`,
    /// `claude` or `copilot` keeps Hermes and OpenClaw conversations labelled as such.
    #[test]
    fn wsl_source_labels_come_from_the_app_never_the_distro_or_user() {
        for user in [
            "roo", "cline", "continue", "zed", "kilo", "cody", "copilot", "claude", "codex",
            "cursor", "gemini", "openclaw", "hermes", "dev",
        ] {
            for (tail, expected) in [
                ("hermes_sessions", "Hermes/NemoClaw"),
                ("hermes_state_sessions", "Hermes/NemoClaw"),
                ("openclaw_state_sessions", "OpenClaw"),
                ("openclaw_sessions", "OpenClaw"),
                ("openclaw_memory", "OpenClaw"),
                ("claude_skills", "Claude"),
                ("codex_skills", "ChatGPT"),
            ] {
                let kind = format!("wsl_ubuntu_24_04_{user}_{tail}");
                assert_eq!(session_kind_for_source(&kind), expected, "{kind}");
            }
        }
        // The kinds the live WSL registration builds, for a user named like an app.
        #[cfg(windows)]
        {
            let mut sources = Vec::new();
            push_wsl_home_sources(
                &mut sources,
                "Ubuntu",
                Path::new(r"\\wsl.localhost\Ubuntu\home\roo"),
            );
            let wsl_kinds: Vec<&str> = sources
                .iter()
                .map(|source| source.kind.as_str())
                .filter(|kind| kind.starts_with("wsl_"))
                .collect();
            assert!(!wsl_kinds.is_empty());
            for kind in wsl_kinds {
                assert_ne!(session_kind_for_source(kind), "Roo Code", "{kind}");
                assert_ne!(session_kind_for_source(kind), "Other AI app", "{kind}");
                // OpenClaw is switched off: none of its WSL sources is registered.
                assert!(!kind.contains("_openclaw_"), "{kind}");
            }
            // A user named "openclaw" keeps their Hermes sources, labelled Hermes.
            let mut sources = Vec::new();
            push_wsl_home_sources(
                &mut sources,
                "Ubuntu",
                Path::new(r"\\wsl.localhost\Ubuntu\home\openclaw"),
            );
            let hermes: Vec<&str> = sources
                .iter()
                .map(|source| source.kind.as_str())
                .filter(|kind| kind.ends_with("_hermes_sessions"))
                .collect();
            assert_eq!(hermes, ["wsl_ubuntu_openclaw_hermes_sessions"]);
            assert_eq!(session_kind_for_source(hermes[0]), "Hermes/NemoClaw");
            assert!(sources
                .iter()
                .all(|source| !is_retired_source_kind(&source.kind)));
        }
    }

    #[test]
    fn local_editor_detection_reports_each_extension_once_from_known_stores() {
        // VS Code, VS Code Insiders and every editor extension (Copilot included) are
        // switched off (RETIRED_APPS), so the editor data probe lists nothing, even
        // with their data on disk inside a kept editor.
        let dir = tempdir().unwrap();
        let appdata = dir.path();
        fs::create_dir_all(appdata.join("Code").join("User")).unwrap();
        for extension in [
            "saoudrizwan.claude-dev",
            "github.copilot",
            "github.copilot-chat",
        ] {
            fs::create_dir_all(
                appdata
                    .join("Cursor")
                    .join("User")
                    .join("globalStorage")
                    .join(extension),
            )
            .unwrap();
        }
        assert!(editor_local_data_apps(Some(appdata)).is_empty());
        assert!(editor_local_data_apps(None).is_empty());
    }

    #[test]
    fn editor_presence_reports_data_not_installation_and_keeps_host_separate() {
        let dir = tempdir().unwrap();
        assert!(editor_local_data_apps(None).is_empty());
        assert!(editor_local_data_apps(Some(dir.path())).is_empty());
        fs::create_dir_all(
            dir.path()
                .join("Cursor/User/globalStorage/github.copilot-chat"),
        )
        .unwrap();
        // Copilot data inside Cursor does not list Copilot (switched off), and Cursor
        // itself is reported by detect_installed_apps from its own folder, not here.
        assert!(editor_local_data_apps(Some(dir.path())).is_empty());
    }

    #[test]
    fn vscode_workspace_registry_missing_empty_and_invalid_profiles_are_empty() {
        let dir = tempdir().unwrap();
        for editor in ["Code", "Code - Insiders", "VSCodium"] {
            let user_dir = dir.path().join(editor).join("User");
            assert!(read_vscode_workspace_registry(&user_dir).is_empty());
            assert!(
                !user_dir.exists(),
                "reading must not create an editor profile"
            );
            let storage = user_dir.join("workspaceStorage");
            fs::create_dir_all(&storage).unwrap();
            assert!(read_vscode_workspace_registry(&user_dir).is_empty());
            for (name, body) in [
                ("invalid-json", "{broken"),
                ("empty-record", "{}"),
                ("wrong-folder-type", r#"{"folder":42}"#),
            ] {
                let record = storage.join(name).join("workspace.json");
                fs::create_dir_all(record.parent().unwrap()).unwrap();
                fs::write(&record, body).unwrap();
                assert!(read_vscode_workspace_registry(&user_dir).is_empty());
                assert_eq!(fs::read_to_string(&record).unwrap(), body);
            }
        }
    }

    #[test]
    fn vscode_registry_workspace_keeps_its_editor_attribution() {
        // Cursor shares the VS Code workspace-registry reader. A Cursor workspace
        // stays a project attributed to Cursor; a VS Code one (switched off,
        // RETIRED_APPS) is no longer read at all.
        let dir = tempdir_projectlike();
        let project = dir.path().join("workspace-without-markers");
        let vscode_only = dir.path().join("vscode-only-workspace");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&vscode_only).unwrap();
        let appdata = dir.path().join("appdata");
        for (editor, folder) in [("Cursor", &project), ("Code", &vscode_only)] {
            let workspace = appdata
                .join(editor)
                .join("User")
                .join("workspaceStorage")
                .join("workspace-id");
            fs::create_dir_all(&workspace).unwrap();
            let uri = format!("file:///{}", folder.to_string_lossy().replace('\\', "/"));
            fs::write(
                workspace.join("workspace.json"),
                serde_json::json!({"folder": uri}).to_string(),
            )
            .unwrap();
        }
        let mut candidates = BTreeMap::new();
        add_registry_project_candidates(
            dir.path(),
            &editor_workspace_dirs(&appdata),
            None,
            &mut candidates,
        );
        let candidate = candidates
            .get(&candidate_key(&project))
            .expect("explicit Cursor workspace is a project");
        assert!(candidate.source_kinds.contains("app_project_registry"));
        assert!(!candidates.contains_key(&candidate_key(&vscode_only)));
        let mut owners = RegistryOwners::new();
        record_editor_registry_owners(&mut owners, &appdata);
        let attribution = finish_registry_owners(owners);
        let (primary, all) = attribution.get(&candidate_key(&project)).unwrap();
        assert_eq!(primary, "cursor");
        assert_eq!(all, &vec!["cursor".to_string()]);
        assert!(!attribution.contains_key(&candidate_key(&vscode_only)));
    }

    #[test]
    fn copilot_instructions_identify_the_containing_project() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("copilot-project");
        fs::create_dir_all(project.join(".github")).unwrap();
        fs::write(
            project.join(".github").join("copilot-instructions.md"),
            "# Conventions",
        )
        .unwrap();
        assert!(has_project_identity(&project));
        assert!(project_markers_in_dir(&project)
            .iter()
            .any(|marker| marker.kind == "copilot_instructions"));
    }

    #[test]
    fn vscode_like_sources_include_agent_extension_task_storage() {
        let dir = tempdir().unwrap();
        let user_dir = dir.path().join("Code").join("User");
        let mut sources = Vec::new();
        push_vscode_like_sources(&mut sources, dir.path(), "test_host", "Test Host", user_dir);
        let kinds = sources
            .iter()
            .map(|source| source.kind.as_str())
            .collect::<BTreeSet<_>>();

        // The host's own workspace and global stores are still built (Cursor and
        // Antigravity share this code path through push_vscode_extension_ai_sources).
        assert!(kinds.contains("test_host_workspace_storage"));
        assert!(kinds.contains("test_host_global_state"));
        // Every extension is switched off (RETIRED_APPS), in every host: Cline, Roo
        // Code, Continue, Kilo Code, Sourcegraph Cody and GitHub Copilot.
        for retired in [
            "test_host_cline_tasks",
            "test_host_roo_tasks",
            "test_host_continue_extension",
            "test_host_kilo_tasks",
            "test_host_cody",
            "test_host_copilot_chat",
            "test_host_copilot",
        ] {
            assert!(!kinds.contains(retired), "{retired}");
        }
        for extension in [
            "saoudrizwan.claude-dev",
            "github.copilot-chat",
            "github.copilot",
            "sourcegraph.cody-ai",
            "kilocode.kilo-code",
        ] {
            assert!(
                !sources
                    .iter()
                    .any(|source| source.path.ends_with(format!("globalStorage\\{extension}"))),
                "{extension}"
            );
        }
    }

    #[test]
    fn zed_sources_are_switched_off() {
        // Zed is in RETIRED_APPS: its four conversation locations stay written in
        // push_zed_sources so it can come back, but none of them is registered.
        let dir = tempdir().unwrap();
        let appdata = dir.path().join("AppData").join("Roaming");
        let localappdata = dir.path().join("AppData").join("Local");
        let mut sources = Vec::new();
        push_zed_sources(
            &mut sources,
            dir.path(),
            Some(appdata.clone()),
            Some(localappdata.clone()),
        );
        assert!(sources.is_empty());
        for kind in [
            "zed_config_conversations",
            "zed_data_conversations",
            "zed_windows_roaming_conversations",
            "zed_windows_local_conversations",
        ] {
            assert_eq!(
                retired_app_for_source_kind(kind).map(|app| app.id),
                Some("zed")
            );
        }
    }

    /// Owner decisions of 27 Nov 2026: the AI apps never tested on a real install
    /// with real data are switched off (seven, then Kilo Code and Sourcegraph Cody,
    /// then VS Code, VS Code Insiders, GitHub Copilot and OpenClaw). None of them is
    /// ever registered as a discovery source, detected as installed or listed; every
    /// kept app (and the stores it shares with a switched-off app) still is.
    #[test]
    fn retired_apps_are_never_registered_detected_or_listed() {
        let retired: BTreeSet<&str> = RETIRED_APPS.iter().map(|app| app.id).collect();
        assert_eq!(
            retired,
            BTreeSet::from([
                "cline",
                "roo",
                "continue",
                "windsurf",
                "gemini",
                "zed",
                "vscodium",
                "kilo",
                "cody",
                "vscode",
                "vscode_insiders",
                "copilot",
                "openclaw",
            ])
        );

        // Every source kind each switched-off app used to register is now off.
        for kind in [
            "vscode_cline_tasks",
            "cursor_cline_tasks",
            "antigravity_cline_tasks",
            "antigravity_ide_roo_tasks",
            "vscode_insiders_roo_tasks",
            "roo_home",
            "continue_home",
            "cursor_continue_extension",
            "windsurf_documents",
            "windsurf_workspace_storage",
            "windsurf_global_state",
            "windsurf_copilot_chat",
            "windsurf_next_workspace_storage",
            "windsurf_next_global_state",
            "gemini_cli_tmp",
            "zed_data_conversations",
            "vscodium_workspace_storage",
            "vscodium_global_state",
            "vscodium_copilot_chat",
            "vscode_kilo_tasks",
            "cursor_kilo_tasks",
            "antigravity_ide_kilo_tasks",
            "vscode_cody",
            "vscode_insiders_cody",
            "antigravity_ide_cody",
            "vscode_workspace_storage",
            "vscode_global_state",
            "vscode_insiders_workspace_storage",
            "vscode_insiders_global_state",
            "vscode_copilot_chat",
            "vscode_copilot",
            "vscode_insiders_copilot_chat",
            "cursor_copilot_chat",
            "cursor_copilot",
            "antigravity_copilot_chat",
            "antigravity_ide_copilot",
            "copilot_skills",
            "openclaw_home",
            "openclaw_state_sessions",
            "openclaw_skills",
            "openclaw_sessions",
            "openclaw_memory",
            "openclaw_legacy_sessions",
            // OpenClaw inside WSL is matched on its own app token, whatever the
            // distro or user is called (a user named "hermes" too).
            "wsl_ubuntu_dev_openclaw_home",
            "wsl_ubuntu_hermes_openclaw_state_sessions",
            "wsl_ubuntu_roo_openclaw_sessions",
            "wsl_debian_kilo_openclaw_memory",
            "wsl_ubuntu_24_04_dev_openclaw_skills",
        ] {
            assert!(is_retired_source_kind(kind), "{kind} must be switched off");
        }
        assert_eq!(
            retired_app_for_source_kind("vscode_insiders_global_state").map(|app| app.id),
            Some("vscode_insiders")
        );
        assert_eq!(
            retired_app_for_source_kind("vscode_global_state").map(|app| app.id),
            Some("vscode")
        );
        // Kept apps, including the stores they share with a switched-off app.
        for kind in [
            "codex_sessions",
            "codex_archived_sessions",
            "codex_skills",
            "codex_index",
            "codex_state",
            "claude_code_projects",
            "claude_app_sessions",
            "claude_local_agent_sessions",
            "cursor_workspace_storage",
            "cursor_global_state",
            "cursor_ide_chats",
            "cursor_project_transcripts",
            "cursor_skills",
            "cursor_skills_legacy",
            "gemini_antigravity_brain",
            "gemini_antigravity_conversations",
            "gemini_antigravity_ide_conversations",
            "gemini_antigravity_ide_brain",
            "gemini_skills",
            "antigravity_workspace_storage",
            "antigravity_ide_workspace_storage",
            "opencode_state",
            "omp_sessions",
            "nemoclaw_home",
            "nemoclaw_sessions",
            "nemoclaw_skills",
            "nemoclaw_sandboxes",
            "hermes_home",
            "hermes_state_sessions",
            "hermes_skills",
            "shared_agent_skills",
            "deep_scan_root",
            "app_project_registry",
            // WSL kinds carry distro and user names; a user called "zed", "roo",
            // "openclaw" or "copilot" must not lose their Hermes, Claude or Codex data.
            "wsl_ubuntu_zed_hermes_sessions",
            "wsl_ubuntu_openclaw_hermes_sessions",
            "wsl_ubuntu_openclaw_hermes_state_sessions",
            "wsl_debian_windsurf_hermes_state_sessions",
            "wsl_ubuntu_cody_hermes_sessions",
            "wsl_ubuntu_copilot_claude_skills",
            "wsl_ubuntu_vscode_codex_skills",
            "wsl_ubuntu_openclaw_nemoclaw_sessions",
        ] {
            assert!(!is_retired_source_kind(kind), "{kind} must stay on");
        }

        // The live registration on this machine never yields a switched-off source.
        let sources = discovery_sources();
        for source in &sources {
            assert!(
                !is_retired_source_kind(&source.kind),
                "{} must not be registered",
                source.kind
            );
            // WSL labels carry the distro and user name ("WSL Ubuntu (zed) ..."), so
            // only labels of non-WSL sources are checked: they are this PC-independent.
            if source.kind.starts_with("wsl_") {
                continue;
            }
            let label = source.label.to_lowercase();
            for word in [
                "cline",
                "roo code",
                "continue",
                "windsurf",
                "gemini cli",
                "zed",
                "vscodium",
                "kilo",
                "cody",
                "visual studio code",
                "vs code",
                "copilot",
                "openclaw",
            ] {
                assert!(!label.contains(word), "{} names {word}", source.label);
            }
        }
        let kinds: BTreeSet<&str> = sources.iter().map(|source| source.kind.as_str()).collect();
        if home_dir().is_some() {
            for kept in [
                "codex_sessions",
                "claude_code_projects",
                "gemini_antigravity_brain",
                "gemini_antigravity_conversations",
                "gemini_skills",
                "opencode_state",
                "omp_sessions",
                "hermes_state_sessions",
                "nemoclaw_sessions",
            ] {
                assert!(kinds.contains(kept), "{kept} must stay registered");
            }
        }
        if env_path("APPDATA").is_some() {
            for kept in [
                "cursor_workspace_storage",
                "cursor_ide_chats",
                "antigravity_workspace_storage",
                "claude_app_sessions",
            ] {
                assert!(kinds.contains(kept), "{kept} must stay registered");
            }
        }

        // Workspace attribution reads only kept editors.
        let editors: BTreeSet<&str> = editor_workspace_dirs(Path::new(r"C:\appdata"))
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        assert_eq!(editors, BTreeSet::from(["cursor", "antigravity"]));
        let editor_dirs: Vec<PathBuf> = editor_workspace_dirs(Path::new(r"C:\appdata"))
            .into_iter()
            .map(|(dir, _)| dir)
            .collect();
        assert_eq!(
            editor_dirs,
            [
                PathBuf::from(r"C:\appdata\Cursor\User"),
                PathBuf::from(r"C:\appdata\Antigravity\User"),
                PathBuf::from(r"C:\appdata\Antigravity IDE\User"),
            ]
        );

        // Never detected as installed, and the kept apps are all still offered.
        let apps = detect_installed_apps();
        for app in &apps {
            assert!(!is_retired_app(&app.id), "{} must not be listed", app.id);
        }
        let ids: BTreeSet<&str> = apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(
            ids,
            BTreeSet::from([
                "opencode",
                "omp",
                "claude",
                "codex",
                "cursor",
                "antigravity",
                "hermes"
            ])
        );
        for id in [
            "wsl:zed",
            "wsl:cline",
            "windsurf_next",
            "gemini",
            "kilo",
            "cody",
            "wsl:kilo",
            "vscode",
            "vscode_insiders",
            "copilot",
            "openclaw",
            "wsl:openclaw",
        ] {
            assert!(is_retired_app(id), "{id}");
        }
        for id in [
            "wsl",
            "wsl:claude",
            "wsl:codex",
            "wsl:hermes",
            "antigravity",
            "cursor",
            "hermes",
        ] {
            assert!(!is_retired_app(id), "{id}");
        }
    }

    /// Cursor and Antigravity share code with the switched-off VS Code family; every
    /// source they had before the switch-off is still registered, at the same path
    /// and with the same reader.
    #[test]
    fn cursor_and_antigravity_keep_every_source_they_had() {
        let (Some(home), Some(appdata)) = (home_dir(), env_path("APPDATA")) else {
            return;
        };
        let sources = discovery_sources();
        let find = |kind: &str| {
            sources
                .iter()
                .find(|source| source.kind == kind)
                .unwrap_or_else(|| panic!("{kind} must stay registered"))
        };
        let cursor_user = appdata.join("Cursor").join("User");
        for (kind, path, mode) in [
            (
                "cursor_workspace_storage",
                cursor_user.join("workspaceStorage"),
                SourceMode::TextMetadata,
            ),
            (
                "cursor_global_state",
                cursor_user.join("globalStorage").join("state.vscdb"),
                SourceMode::SqliteMetadata,
            ),
            (
                "cursor_ide_chats",
                cursor_user.join("globalStorage").join("state.vscdb"),
                SourceMode::CursorIdeChats,
            ),
            (
                "cursor_project_transcripts",
                home.join(".cursor").join("projects"),
                SourceMode::CursorProjectTranscripts,
            ),
            (
                "cursor_skills",
                home.join(".cursor").join("skills"),
                SourceMode::KnownFolder,
            ),
            (
                "cursor_skills_legacy",
                home.join(".cursor").join("skills-cursor"),
                SourceMode::KnownFolder,
            ),
            (
                "antigravity_workspace_storage",
                appdata
                    .join("Antigravity")
                    .join("User")
                    .join("workspaceStorage"),
                SourceMode::TextMetadata,
            ),
            (
                "antigravity_ide_workspace_storage",
                appdata
                    .join("Antigravity IDE")
                    .join("User")
                    .join("workspaceStorage"),
                SourceMode::TextMetadata,
            ),
            (
                "gemini_antigravity_brain",
                home.join(".gemini").join("antigravity").join("brain"),
                SourceMode::TextMetadata,
            ),
            (
                "gemini_antigravity_conversations",
                home.join(".gemini")
                    .join("antigravity")
                    .join("conversations"),
                SourceMode::TextMetadata,
            ),
            (
                "gemini_antigravity_ide_conversations",
                home.join(".gemini")
                    .join("antigravity-ide")
                    .join("conversations"),
                SourceMode::TextMetadata,
            ),
            (
                "gemini_antigravity_ide_brain",
                home.join(".gemini").join("antigravity-ide").join("brain"),
                SourceMode::TextMetadata,
            ),
            (
                "gemini_skills",
                home.join(".gemini").join("skills"),
                SourceMode::KnownFolder,
            ),
        ] {
            let source = find(kind);
            assert_eq!(source.path, path, "{kind}");
            assert_eq!(source.mode, mode, "{kind}");
        }
        // Their session labels are unchanged.
        assert_eq!(session_kind_for_source("cursor_ide_chats"), "Cursor");
        assert_eq!(
            session_kind_for_source("gemini_antigravity_conversations"),
            "Antigravity"
        );
    }

    /// Data of a switched-off editor or extension is never evidence of a kept app,
    /// and never makes Cursor or Antigravity disappear.
    #[test]
    fn retired_hosts_and_extensions_never_hide_or_fake_a_kept_app() {
        let dir = tempdir().unwrap();
        let appdata = dir.path();
        for editor in [
            "Code",
            "Code - Insiders",
            "Windsurf",
            "Windsurf - Next",
            "VSCodium",
            "Cursor",
            "Antigravity",
        ] {
            for extension in [
                "saoudrizwan.claude-dev",
                "rooveterinaryinc.roo-cline",
                "continue.continue",
                "kilocode.kilo-code",
                "sourcegraph.cody-ai",
                "github.copilot-chat",
                "github.copilot",
            ] {
                fs::create_dir_all(
                    appdata
                        .join(editor)
                        .join("User/globalStorage")
                        .join(extension),
                )
                .unwrap();
            }
        }
        // VS Code, VS Code Insiders, VSCodium and every extension are switched off:
        // the editor data probe lists none of them, even with all of them on disk.
        assert!(editor_local_data_apps(Some(appdata)).is_empty());
        // Cursor's and Antigravity's extension stores register nothing now; their
        // own stores are registered by discovery_sources and checked in
        // cursor_and_antigravity_keep_every_source_they_had.
        for host in ["cursor", "antigravity"] {
            let mut sources = Vec::new();
            push_vscode_extension_ai_sources(
                &mut sources,
                host,
                host,
                appdata.join(host).join("User"),
            );
            assert!(sources.is_empty(), "{host}");
        }
        let mut sources = Vec::new();
        push_vscode_like_sources(
            &mut sources,
            appdata,
            "vscode",
            "Visual Studio Code",
            appdata.join("Code").join("User"),
        );
        assert!(sources.is_empty());
    }

    #[test]
    fn marks_registered_and_nested_candidates() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("workspace");
        let nested = root.join("inner");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("README.md"), "# Inner").unwrap();
        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known folder".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);
        mark_registered_state(
            &mut candidates,
            &[RegisteredRoot {
                project_id: Some(42),
                path: root,
            }],
        );

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .find(|candidate| candidate.path.ends_with("inner"))
            .unwrap();
        assert!(!candidate.already_registered);
        assert!(candidate.nested_under_registered.is_some());
        assert_eq!(candidate.overlap_kind, "inside_registered_root");
        assert_eq!(candidate.project_kind, "documentation_project");
    }

    #[test]
    fn detects_ai_tool_rule_directories_without_readme() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("rules-only");
        fs::create_dir_all(project.join(".roo").join("rules")).unwrap();
        fs::write(project.join(".windsurfrules"), "Use local rules").unwrap();
        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known folder".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .find(|candidate| candidate.path.ends_with("rules-only"))
            .unwrap();
        assert_eq!(candidate.project_kind, "ai_assisted_project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "roo_rules_dir"));
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "windsurf_rules"));
    }

    #[cfg(windows)]
    fn create_test_directory_link(target: &Path, link: &Path) -> std::io::Result<()> {
        use std::process::{Command, Stdio};

        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return Ok(());
        }
        let status = Command::new("cmd.exe")
            .arg("/d")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| std::io::Error::other(format!("mklink /J failed with {status}")))
    }

    #[cfg(windows)]
    #[test]
    fn linked_marker_directories_do_not_create_project_identity_or_signals() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("apparent-project");
        let outside_git = dir.path().join("outside-git");
        let outside_cursor = dir.path().join("outside-cursor");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&outside_git).unwrap();
        fs::create_dir_all(&outside_cursor).unwrap();
        fs::write(outside_git.join("HEAD"), "ref: refs/heads/private\n").unwrap();
        fs::write(outside_cursor.join("private.md"), "# outside rules").unwrap();
        create_test_directory_link(&outside_git, &project.join(".git")).unwrap();
        fs::create_dir_all(project.join(".cursor")).unwrap();
        create_test_directory_link(&outside_cursor, &project.join(".cursor").join("rules"))
            .unwrap();

        assert!(project.join(".git").is_dir());
        assert!(project.join(".cursor").join("rules").is_dir());
        assert!(!has_project_identity(&project));
        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known folder".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);
        assert!(!candidates.contains_key(&candidate_key(&project)));

        fs::remove_dir(project.join(".git")).unwrap();
        fs::remove_dir(project.join(".cursor").join("rules")).unwrap();
        assert!(outside_git.join("HEAD").is_file());
        assert!(outside_cursor.join("private.md").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn linked_discovery_roots_and_registry_cwds_fail_closed() {
        let dir = tempdir().unwrap();
        let outside = dir.path().join("outside-project");
        let linked = dir.path().join("recorded-project");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("package.json"), "{}").unwrap();
        fs::write(outside.join("session.json"), "{\"cwd\":\"private\"}").unwrap();
        create_test_directory_link(&outside, &linked).unwrap();

        assert!(!discovery_metadata_directory_exists(&linked));
        assert_eq!(canonical_or_original(&linked), linked);
        assert_eq!(nearest_project_root_for_path(&linked), None);
        assert!(!is_registry_project_path(&linked, true, 2));
        let source = DiscoverySource {
            kind: "test_registry".to_string(),
            label: "Test registry".to_string(),
            path: dir.path().join("registry.json"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        assert_eq!(
            app_attribution_project_root(&source, &linked.to_string_lossy()),
            None
        );
        assert!(bounded_metadata_files(&linked, 3, 50).is_empty());

        fs::remove_dir(&linked).unwrap();
        assert!(outside.join("package.json").is_file());
        assert!(outside.join("session.json").is_file());
    }

    #[test]
    fn generic_unc_discovery_paths_are_rejected_lexically() {
        let unc = Path::new(r"\\CodeHangar-NoSuch-Host\NoSuchShare\project");
        let wsl = Path::new(r"\\wsl.localhost\CodeHangar-Test\home\user\project");

        assert!(is_unc_path(unc));
        assert!(!is_wsl_unc_path(unc));
        assert!(!discovery_metadata_probe_allowed(unc));
        assert!(!discovery_metadata_probe_allowed_with_wsl(unc, true));
        assert!(!discovery_metadata_probe_allowed_with_wsl(wsl, false));
        assert!(discovery_metadata_probe_allowed_with_wsl(wsl, true));
        assert_eq!(canonical_or_original(unc), unc.to_path_buf());
        assert_eq!(existing_directory_candidate(&unc.to_string_lossy()), None);
        assert_eq!(nearest_project_root_for_path(unc), None);
        assert!(bounded_metadata_files(unc, 2, 10).is_empty());
    }

    #[test]
    fn source_and_identity_gates_run_before_any_unc_metadata_probe() {
        let generic = Path::new(r"\\CodeHangar-NoSuch-Host\NoSuchShare\project");
        let wsl = Path::new(r"\\wsl.localhost\CodeHangar-Test\home\user\project");

        for (path, wsl_enabled) in [(generic, false), (generic, true), (wsl, false)] {
            let local_called = std::cell::Cell::new(false);
            let wsl_called = std::cell::Cell::new(false);
            assert!(!discovery_metadata_entry_exists_with(
                path,
                wsl_enabled,
                |_| {
                    local_called.set(true);
                    true
                },
                |_| {
                    wsl_called.set(true);
                    true
                }
            ));
            assert!(
                !local_called.get() && !wsl_called.get(),
                "blocked UNC source reached its metadata probe"
            );
        }

        // A WSL source is probed only after the user has enabled WSL discovery.
        // The injected closures prove both the gate ordering and selection of the
        // narrow WSL API without touching the share.
        let local_called = std::cell::Cell::new(false);
        let wsl_called = std::cell::Cell::new(false);
        assert!(discovery_metadata_entry_exists_with(
            wsl,
            true,
            |_| {
                local_called.set(true);
                true
            },
            |_| {
                wsl_called.set(true);
                true
            }
        ));
        assert!(!local_called.get());
        assert!(wsl_called.get());

        // Passive key/authority comparisons are stricter than an opted-in scan:
        // they never probe either UNC namespace and retain exact lexical keys.
        for path in [generic, wsl] {
            assert!(direct_local_path_identity(path).is_none());
            assert!(candidate_key(path).starts_with("exact:"));
        }
    }

    #[test]
    fn startup_unc_home_and_cloud_classification_never_probe_metadata() {
        // Model USERPROFILE/HOME supplied as a generic UNC share. Source
        // construction is lexical (`home.join(...)`), so both the existence gate
        // and later cloud classification must reject it before either local or
        // WSL metadata code runs.
        let home = Path::new(r"\\CodeHangar-NoSuch-Host\Profiles\someone");
        let documents = home.join("Documents");
        let local_called = std::cell::Cell::new(false);
        let wsl_called = std::cell::Cell::new(false);
        assert!(!discovery_metadata_entry_exists_with(
            &documents,
            false,
            |_| {
                local_called.set(true);
                true
            },
            |_| {
                wsl_called.set(true);
                true
            }
        ));
        assert!(!local_called.get() && !wsl_called.get());

        let identity_called = std::cell::Cell::new(false);
        assert!(!is_cloud_backed_path_with(&documents, |_| {
            identity_called.set(true);
            None
        }));
        assert!(
            !identity_called.get(),
            "cloud classification inspected a blocked startup UNC source"
        );

        // A lexical OneDrive root is already classified without an identity
        // lookup. This keeps even an environment-provided root free of surprise
        // metadata I/O during source construction/classification.
        if let Some(local_home) = home_dir() {
            let one_drive_project = local_home.join("OneDrive").join("Projects");
            let identity_called = std::cell::Cell::new(false);
            assert!(is_cloud_backed_path_with(&one_drive_project, |_| {
                identity_called.set(true);
                None
            }));
            assert!(!identity_called.get());
        }
    }

    #[test]
    fn deep_scan_finds_nested_project_and_selected_project_root() {
        let dir = tempdir().unwrap();
        let project = dir
            .path()
            .join("a")
            .join("b")
            .join("c")
            .join("deep-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Deep").unwrap();
        fs::write(project.join("SKILL.md"), "---\nname: deep\n---\n").unwrap();

        let report = discover_projects_in_root_with_source_provider(
            dir.path(),
            &[],
            DiscoveryOptions {
                limit: 20,
                ..Default::default()
            },
            Vec::new,
        );
        assert!(report
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("deep-project")));
        assert_eq!(report.searched_locations.len(), 1);
        assert_eq!(report.searched_locations[0].source_kind, "deep_scan_root");
        assert_eq!(report.searched_locations[0].path, display_path(dir.path()));
        assert!(report.sessions.is_empty());

        let root_report = discover_projects_in_root_with_source_provider(
            &project,
            &[],
            DiscoveryOptions {
                limit: 20,
                ..Default::default()
            },
            Vec::new,
        );
        assert_eq!(root_report.searched_locations.len(), 1);
        assert_eq!(
            root_report.searched_locations[0].path,
            display_path(&project)
        );
        assert!(root_report.sessions.is_empty());
        let root_candidate = root_report
            .candidates
            .iter()
            .find(|candidate| candidate.path.ends_with("deep-project"))
            .unwrap();
        assert_eq!(root_candidate.project_kind, "ai_assisted_project");
        assert!(root_candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "skill_definition"));
    }

    #[test]
    fn recycle_safety_folders_are_never_indexed() {
        // A Recycle Bin send gives each file a second name in a hidden
        // `.codehangar-recycle-safety-<n>` folder, sometimes next to the
        // cleanup target. Those names must never turn into a project.
        for name in [
            ".codehangar-recycle-safety",
            ".codehangar-recycle-safety-12",
            ".CodeHangar-Recycle-Safety-7",
        ] {
            assert!(skip_dir(&Path::new(r"C:\work").join(name)), "{name}");
            assert!(
                is_probably_system_or_noise(&Path::new(r"C:\work").join(name).join("app")),
                "{name}"
            );
        }
        assert!(!skip_dir(Path::new(r"C:\work\codehangar-recycle")));

        let dir = tempdir().unwrap();
        let real = dir.path().join("a").join("real-project");
        let safety = dir
            .path()
            .join("a")
            .join(".codehangar-recycle-safety-7")
            .join("copied-project");
        for project in [&real, &safety] {
            fs::create_dir_all(project).unwrap();
            fs::write(project.join("README.md"), "# Project").unwrap();
            fs::write(project.join("SKILL.md"), "---\nname: p\n---\n").unwrap();
            fs::write(project.join("package.json"), "{}").unwrap();
        }
        let report = discover_projects_in_root_with_source_provider(
            dir.path(),
            &[],
            DiscoveryOptions {
                limit: 20,
                ..Default::default()
            },
            Vec::new,
        );
        assert!(report
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("real-project")));
        assert!(
            report.candidates.iter().all(|candidate| !candidate
                .path
                .to_ascii_lowercase()
                .contains(".codehangar-recycle-safety")),
            "{:?}",
            report
                .candidates
                .iter()
                .map(|candidate| &candidate.path)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn deep_scan_missing_root_does_not_collect_global_sources() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing");
        let report = discover_projects_in_root_with_source_provider(
            &missing,
            &[],
            DiscoveryOptions::default(),
            || panic!("an absent root must not collect global sources"),
        );

        assert!(report.candidates.is_empty());
        assert!(report.sessions.is_empty());
        assert_eq!(report.searched_locations.len(), 1);
        assert_eq!(report.searched_locations[0].path, display_path(&missing));
        assert!(!report.searched_locations[0].exists);
    }

    #[test]
    fn deep_scan_links_global_sessions_to_in_root_folders() {
        // The project a deep scan should auto-add: it lives under the scanned
        // root and a local session (stored elsewhere) has worked in it.
        let root = tempdir().unwrap();
        let in_root_project = root.path().join("code-hangar");
        fs::create_dir_all(&in_root_project).unwrap();
        fs::write(in_root_project.join("README.md"), "# CH").unwrap();
        fs::write(in_root_project.join("AGENTS.md"), "ctx").unwrap();

        // A project the same session references but that sits OUTSIDE the root —
        // a root-scoped deep scan must prune it.
        let outside = tempdir().unwrap();
        let outside_project = outside.path().join("other-project");
        fs::create_dir_all(&outside_project).unwrap();
        fs::write(outside_project.join("package.json"), "{}").unwrap();

        // The transcript lives in its own global location (mimicking ~/.claude),
        // pointing at both projects via cwd.
        let session_home = tempdir().unwrap();
        let transcript = session_home.path().join("session.jsonl");
        fs::write(
            &transcript,
            format!(
                "{{\"cwd\":\"{}\"}}\n{{\"cwd\":\"{}\"}}\n",
                in_root_project.to_string_lossy().replace('\\', "\\\\"),
                outside_project.to_string_lossy().replace('\\', "\\\\"),
            ),
        )
        .unwrap();
        let global_session_source = DiscoverySource {
            kind: "claude_code_sessions".to_string(),
            label: "Claude Code conversations".to_string(),
            path: session_home.path().to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };

        // Exercise the whole root-scoped report using only the synthetic store,
        // including the cross-reference of sessions outside the selected root.
        let mut source_collections = 0;
        let report = discover_projects_in_root_with_source_provider(
            root.path(),
            &[],
            DiscoveryOptions::default(),
            || {
                source_collections += 1;
                vec![global_session_source.clone()]
            },
        );
        assert_eq!(source_collections, 2);
        assert_eq!(report.searched_locations.len(), 2);
        assert_eq!(report.searched_locations[0].source_kind, "deep_scan_root");
        assert_eq!(report.searched_locations[0].path, display_path(root.path()));
        assert_eq!(
            report.searched_locations[1].source_kind,
            "claude_code_sessions"
        );
        assert_eq!(
            report.searched_locations[1].path,
            display_path(session_home.path())
        );

        // The in-root project picked up the session link → strong / auto-addable.
        let linked = report
            .candidates
            .iter()
            .find(|candidate| candidate.path.ends_with("code-hangar"))
            .expect("in-root project should be a candidate");
        assert!(
            linked
                .signals
                .iter()
                .any(|signal| signal.kind == "session_path"),
            "in-root project should be linked to the global session"
        );

        // The out-of-root project the session also referenced is pruned.
        assert!(
            !report
                .candidates
                .iter()
                .any(|candidate| candidate.path.ends_with("other-project")),
            "out-of-root project must not leak into a root-scoped deep scan"
        );

        // The linking session is retained.
        assert!(
            !report.sessions.is_empty(),
            "the linking session should be retained"
        );
    }

    #[test]
    fn folder_search_does_not_build_projects_outside_the_searched_folder() {
        // Search a folder or drive on three tiny folders took over a minute on a
        // real PC: the sweep of every AI app's conversations fully built each
        // project those conversations point to (a folder-size estimate, marker
        // probes, a title read) and only then threw away everything outside the
        // folder searched. Nothing outside it may be estimated or probed now.
        let root = tempdir().unwrap();
        let in_root_project = root.path().join("m3");
        fs::create_dir_all(&in_root_project).unwrap();
        fs::write(in_root_project.join("README.md"), "# m3").unwrap();

        let outside = tempdir().unwrap();
        let outside_projects = (0..5)
            .map(|index| {
                let project = outside.path().join(format!("elsewhere-{index}"));
                fs::create_dir_all(&project).unwrap();
                fs::write(project.join("package.json"), "{}").unwrap();
                project
            })
            .collect::<Vec<_>>();
        let json_path = |path: &Path| path.to_string_lossy().replace('\\', "\\\\");

        // A cwd-only store (Codex-shaped) and a generic one that scrapes paths.
        let codex_home = tempdir().unwrap();
        let generic_home = tempdir().unwrap();
        for (index, project) in outside_projects.iter().enumerate() {
            fs::write(
                codex_home.path().join(format!("rollout-{index}.jsonl")),
                format!("{{\"cwd\":\"{}\"}}\n", json_path(project)),
            )
            .unwrap();
            fs::write(
                generic_home.path().join(format!("chat-{index}.json")),
                format!(
                    "{{\"note\":\"worked in {} and file:///{}\"}}\n",
                    json_path(project),
                    project.to_string_lossy().replace('\\', "/")
                ),
            )
            .unwrap();
        }
        fs::write(
            codex_home.path().join("rollout-in-root.jsonl"),
            format!("{{\"cwd\":\"{}\"}}\n", json_path(&in_root_project)),
        )
        .unwrap();
        let sources = vec![
            DiscoverySource {
                kind: "codex_sessions".to_string(),
                label: "ChatGPT conversations".to_string(),
                path: codex_home.path().to_path_buf(),
                detail: None,
                mode: SourceMode::TextMetadata,
            },
            DiscoverySource {
                kind: "claude_logs".to_string(),
                label: "Claude desktop logs".to_string(),
                path: generic_home.path().to_path_buf(),
                detail: None,
                mode: SourceMode::TextMetadata,
            },
        ];

        EXPENSIVE_PROBES.with(|log| log.borrow_mut().clear());
        let report = discover_projects_in_root_with_source_provider(
            root.path(),
            &[],
            DiscoveryOptions::default(),
            || sources.clone(),
        );
        let seen = EXPENSIVE_PROBES.with(|log| log.borrow_mut().split_off(0));

        // Same result as before: the in-root project, linked to its conversation.
        let linked = report
            .candidates
            .iter()
            .find(|candidate| candidate.path.ends_with("m3"))
            .expect("the in-root project is still found");
        assert!(linked
            .signals
            .iter()
            .any(|signal| signal.kind == "session_path"));
        assert!(report
            .candidates
            .iter()
            .all(|candidate| !candidate.path.contains("elsewhere-")));

        // The bound: no estimate or disk probe for anything outside the folder.
        let outside_key = display_path(outside.path()).to_ascii_lowercase();
        let wasted = seen
            .iter()
            .filter(|entry| !entry.starts_with("step:"))
            .filter(|entry| {
                entry
                    .to_ascii_lowercase()
                    .replace('/', "\\")
                    .contains(&outside_key)
            })
            .collect::<Vec<_>>();
        assert!(
            wasted.is_empty(),
            "work done outside the searched folder: {wasted:?}"
        );
        assert!(seen
            .iter()
            .any(|entry| entry.starts_with("estimate:")
                && entry.to_ascii_lowercase().ends_with("m3")));

        // What the search was doing was shown step by step, naming each place.
        let steps = seen
            .iter()
            .filter_map(|entry| entry.strip_prefix("step:"))
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            [
                "Looking inside the folder you picked",
                "Checking ChatGPT conversations for work in this folder (1 of 2)",
                "Checking Claude desktop logs for work in this folder (2 of 2)",
            ]
        );
    }

    #[test]
    fn claude_pid_lock_files_are_scanned_but_never_listed_as_sessions() {
        let home = tempdir_projectlike();
        let sessions_dir = home.path().join(".claude").join("sessions");
        fs::create_dir_all(&sessions_dir).unwrap();
        let project = home.path().join("LockedProj");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# p").unwrap();

        // A per-PID lock/heartbeat file — the shape Claude Code actually writes.
        fs::write(
            sessions_dir.join("13464.json"),
            format!(
                "{{\"pid\":13464,\"sessionId\":\"18b6d6cf\",\"cwd\":\"{}\",\"kind\":\"interactive\"}}",
                project.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "claude_code_sessions".to_string(),
            label: "Claude Code conversations".to_string(),
            path: sessions_dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_discovery_source(&source, &mut candidates, &mut sessions);

        // Not a conversation: the lock file must never surface as a session row…
        assert!(
            sessions.is_empty(),
            "PID lock json must not be listed, got: {:?}",
            sessions.keys().collect::<Vec<_>>()
        );
        // …but the cwd it records still feeds project attribution signals.
        assert!(
            candidates.contains_key(&candidate_key(&project)),
            "the lock file's cwd must still contribute the project signal"
        );
        // The listing gate itself: json is lock metadata, jsonl stays listable.
        assert!(!should_list_session_file(
            &sessions_dir.join("13464.json"),
            "claude_code_sessions"
        ));
        assert!(should_list_session_file(
            &sessions_dir.join("conv.jsonl"),
            "claude_code_sessions"
        ));
    }

    #[test]
    fn codex_index_thread_names_retitle_rollout_sessions() {
        let home = tempdir_projectlike();
        let day = home
            .path()
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("06")
            .join("14");
        fs::create_dir_all(&day).unwrap();
        let project = home.path().join("NamedProj");
        fs::create_dir_all(&project).unwrap();

        let rollout =
            day.join("rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl");
        fs::write(
            &rollout,
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{}\"}}}}\n",
                project.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        // BOM-prefixed first line (as Codex writes it) + an uppercase id that must
        // still match the lowercase filename id + an entry with no rollout on disk.
        let index = home.path().join(".codex").join("session_index.jsonl");
        fs::write(
            &index,
            "\u{feff}{\"id\":\"019D6874-29F6-7722-81F8-33B21CD1B6CC\",\"thread_name\":\"Fix the flaky build\",\"updated_at\":\"2026-06-14T10:00:00Z\"}\n{\"id\":\"ffffffff-ffff-ffff-ffff-ffffffffffff\",\"thread_name\":\"Unmatched\"}\n",
        )
        .unwrap();

        // Scan in discovery_sources order: rollouts first, then the index.
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_discovery_source(
            &DiscoverySource {
                kind: "codex_sessions".to_string(),
                label: "Codex sessions".to_string(),
                path: home.path().join(".codex").join("sessions"),
                detail: None,
                mode: SourceMode::TextMetadata,
            },
            &mut candidates,
            &mut sessions,
        );
        scan_discovery_source(
            &DiscoverySource {
                kind: "codex_index".to_string(),
                label: "Codex session index".to_string(),
                path: index,
                detail: None,
                mode: SourceMode::TextMetadata,
            },
            &mut candidates,
            &mut sessions,
        );

        let session = sessions
            .get(&candidate_key(&rollout))
            .expect("the rollout must be listed as a session");
        assert_eq!(
            session.display_name.as_deref(),
            Some("Fix the flaky build"),
            "the index thread_name must retitle the rollout session"
        );

        // The filename-id extractor: exact uuid tail, rollout-only, case-folded.
        assert_eq!(
            codex_rollout_session_id(&rollout).as_deref(),
            Some("019d6874-29f6-7722-81f8-33b21cd1b6cc")
        );
        assert_eq!(
            codex_rollout_session_id(Path::new("rollout-short.jsonl")),
            None
        );
        assert_eq!(
            codex_rollout_session_id(Path::new(
                "transcript-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl"
            )),
            None
        );
    }

    /// A `session_meta` first line embedding the given cwd, exactly as Codex/Claude
    /// write it (double-escaped backslashes so the on-disk JSON is valid).
    fn session_meta_line(cwd: &Path) -> String {
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{}\"}}}}\n",
            cwd.to_string_lossy().replace('\\', "\\\\")
        )
    }

    /// Fix #1: an OVERSIZED (>16 MiB) Claude transcript whose `cwd` is in the head
    /// must still be LISTED and linked. Before the fix its empty-link candidate was
    /// dropped for `claude_code_projects` (not a loose kind) — the real machine lost
    /// 7/20 Claude transcripts (incl. 425/135/91 MB) this way.
    #[test]
    fn oversized_claude_transcript_is_listed_via_head_cwd_probe() {
        let home = tempdir_projectlike();
        let project = home.path().join("BigProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home.path().join(".claude").join("projects").join("BigProj");
        fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("conversation.jsonl");

        // cwd in the head, then pad with cwd-less lines to push size past 16 MiB.
        let mut body = session_meta_line(&project);
        let filler = "{\"type\":\"assistant\",\"content\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}\n";
        while (body.len() as u64) <= SOURCE_TEXT_METADATA_MAX_BYTES + 1024 {
            body.push_str(filler);
        }
        fs::write(&transcript, &body).unwrap();
        assert!(
            fs::metadata(&transcript).unwrap().len() > SOURCE_TEXT_METADATA_MAX_BYTES,
            "fixture must exceed the oversize gate"
        );

        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let session = sessions
            .get(&candidate_key(&transcript))
            .expect("oversized Claude transcript must be listed as a session");
        assert!(
            session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&project)),
            "the oversized transcript must link to its head cwd"
        );
    }

    #[test]
    fn untitled_claude_transcript_uses_first_user_message_as_display_name() {
        let home = tempdir_projectlike();
        let project = home.path().join("NamedProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home
            .path()
            .join(".claude")
            .join("projects")
            .join("NamedProj");
        fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("019f3315-12ff-7071-8534-04fe50ed534e.jsonl");
        fs::write(
            &transcript,
            format!(
                "{}{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"Plan the Safe Manage UX fixes\"}}]}}}}\n",
                session_meta_line(&project)
            ),
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let session = sessions
            .get(&candidate_key(&transcript))
            .expect("Claude transcript must be listed");
        assert_eq!(
            session.display_name.as_deref(),
            Some("Plan the Safe Manage UX fixes")
        );
    }

    #[test]
    fn a_key_in_the_first_message_never_reaches_the_conversation_title() {
        let home = tempdir_projectlike();
        let project = home.path().join("KeyProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home.path().join(".claude").join("projects").join("KeyProj");
        fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("0f3c2a1e-1111-4222-8333-944455556666.jsonl");
        fs::write(
            &transcript,
            format!(
                "{}{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"Please set api_key = abc123fakesecret and keep password: string; as the type\"}}}}\n",
                session_meta_line(&project)
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let listed = finalize_sessions(sessions, &[]);
        let session = listed
            .iter()
            .find(|session| session.path == display_path(&transcript))
            .expect("Claude transcript must be listed");
        assert!(
            !session.display_name.contains("abc123fakesecret"),
            "{}",
            session.display_name
        );
        assert!(
            session.display_name.contains("«redacted»"),
            "{}",
            session.display_name
        );
        assert!(
            session.display_name.contains("password: string;"),
            "{}",
            session.display_name
        );
    }

    #[test]
    fn session_title_cleanup_extracts_wrapped_human_request_and_caps_other_titles() {
        let wrapped = format!(
            "{} Pedido atual: Corrigir os titulos das sessoes",
            "System instructions that must not become a card title. ".repeat(8)
        );
        assert_eq!(
            clean_session_title(&wrapped).as_deref(),
            Some("Corrigir os titulos das sessoes")
        );

        let unstructured = "A deliberately long session title without a request marker that still needs a bounded accessible name";
        let cleaned = clean_session_title(unstructured).expect("long title should remain usable");
        assert_eq!(cleaned.chars().count(), SESSION_TITLE_MAX_CHARS);
        assert!(cleaned.ends_with("..."));

        let command = "<command-message>claude-api</command-message> <command-name>/claude-api</command-name>";
        assert_eq!(
            clean_session_title(command).as_deref(),
            Some("Command /claude-api")
        );
    }

    #[test]
    fn claude_local_json_uses_title_instead_of_local_uuid() {
        let home = tempdir_projectlike();
        let project = home.path().join("LocalClaudeProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home.path().join("claude-code-sessions");
        fs::create_dir_all(&dir).unwrap();
        let session = dir.join("local_47346395-6484-4213-9f0d-3d584747a428.json");
        fs::write(
            &session,
            format!(
                "{{\"cwd\":\"{}\",\"title\":\"Review Safe Manage UX\",\"titleSource\":\"auto\"}}",
                project.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "claude_local_agent_sessions".to_string(),
            label: "Claude agent conversations".to_string(),
            path: dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_metadata_file(&session, &source, &mut candidates, &mut sessions);

        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "Review Safe Manage UX");
    }

    #[test]
    fn technical_claude_display_name_is_replaced_when_title_is_derivable() {
        let home = tempdir_projectlike();
        let project = home.path().join("ReplacementProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home
            .path()
            .join(".claude")
            .join("projects")
            .join("ReplacementProj");
        fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("019f3315-12ff-7071-8534-04fe50ed534e.jsonl");
        fs::write(
            &transcript,
            format!(
                "{}{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"Replace the UUID title\"}}}}\n",
                session_meta_line(&project)
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: dir,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut sessions = BTreeMap::new();
        add_session_candidate_with_display(
            &mut sessions,
            &transcript,
            &source,
            &[project],
            Some("019f3315-12ff-7071-8534-04fe50ed534e.jsonl".to_string()),
            None,
        );

        let session = sessions
            .get(&candidate_key(&transcript))
            .expect("Claude transcript must be listed");
        assert_eq!(
            session.display_name.as_deref(),
            Some("Replace the UUID title")
        );
    }

    /// Fix #1 (Codex side): an oversized Codex rollout lists regardless (kind carries
    /// "session"), but must REGAIN its project link from the head cwd.
    #[test]
    fn oversized_codex_rollout_regains_project_link() {
        let home = tempdir_projectlike();
        let project = home.path().join("CodexBig");
        fs::create_dir_all(&project).unwrap();
        let day = home
            .path()
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("06")
            .join("14");
        fs::create_dir_all(&day).unwrap();
        let rollout =
            day.join("rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl");

        let mut body = session_meta_line(&project);
        let filler =
            "{\"type\":\"response_item\",\"payload\":{\"text\":\"xxxxxxxxxxxxxxxxxxxx\"}}\n";
        while (body.len() as u64) <= SOURCE_TEXT_METADATA_MAX_BYTES + 1024 {
            body.push_str(filler);
        }
        fs::write(&rollout, &body).unwrap();

        let source = DiscoverySource {
            kind: "codex_sessions".to_string(),
            label: "Codex sessions".to_string(),
            path: home.path().join(".codex").join("sessions"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let session = sessions
            .get(&candidate_key(&rollout))
            .expect("oversized Codex rollout must be listed");
        assert!(
            session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&project)),
            "the oversized rollout must regain its cwd link"
        );
    }

    /// Fix #2: a transcript whose head is a flood of cwd-less `queue-operation`
    /// records, with the first `cwd` well past the 64 KB prefix (but under the 1 MiB
    /// probe cap). The line-aware probe must still find it.
    #[test]
    fn late_cwd_after_queue_operation_flood_is_found() {
        let home = tempdir_projectlike();
        let project = home.path().join("LateProj");
        fs::create_dir_all(&project).unwrap();
        let dir = home
            .path()
            .join(".claude")
            .join("projects")
            .join("LateProj");
        fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("conversation.jsonl");

        // ~120 KB of cwd-less queue-operation lines, THEN the cwd line.
        let mut body = String::new();
        let queue_line = "{\"content\":\"do something\",\"operation\":\"append\",\"sessionId\":\"abc\",\"timestamp\":\"2026-06-14T10:00:00Z\",\"type\":\"queue-operation\"}\n";
        while body.len() < 120 * 1024 {
            body.push_str(queue_line);
        }
        let cwd_offset = body.len();
        body.push_str(&session_meta_line(&project));
        fs::write(&transcript, &body).unwrap();
        assert!(
            cwd_offset > SOURCE_FILE_BYTES,
            "the cwd must be beyond the 64 KB prefix for this test to be meaningful"
        );

        // The probe directly finds the late cwd...
        assert_eq!(
            probe_session_cwd(&transcript).as_deref(),
            Some(project.as_path()),
            "line-aware probe must find a cwd past the 64 KB prefix"
        );

        // ...and the full scan links it.
        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let session = sessions
            .get(&candidate_key(&transcript))
            .expect("transcript must be listed");
        assert!(
            session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&project)),
            "the late cwd must be linked to the session"
        );
    }

    /// Build a minimal Codex `threads` state DB with the columns the schema-aware
    /// reader relies on. `rows` are `(id, title, cwd, rollout_path)`.
    fn write_codex_threads_db(path: &Path, rows: &[(&str, &str, &str, &str)]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE threads (id TEXT, rollout_path TEXT, cwd TEXT, title TEXT, archived INTEGER);",
        )
        .unwrap();
        for (id, title, cwd, rollout_path) in rows {
            conn.execute(
                "INSERT INTO threads (id, rollout_path, cwd, title, archived) VALUES (?1, ?2, ?3, ?4, 0)",
                rusqlite::params![id, rollout_path, cwd, title],
            )
            .unwrap();
        }
    }

    /// Fix #3: the schema-aware `threads` reader retitles a rollout session and links
    /// its authoritative `cwd`, matching by filename uuid — and it OVERRIDES a weaker
    /// title the session_index pass may have set, keeping the index a fallback.
    #[test]
    fn codex_threads_state_retitles_and_links_cwd() {
        let home = tempdir_projectlike();
        let project = home.path().join("ThreadProj");
        fs::create_dir_all(&project).unwrap();
        let day = home
            .path()
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("06")
            .join("14");
        fs::create_dir_all(&day).unwrap();
        let uuid = "019d6874-29f6-7722-81f8-33b21cd1b6cc";
        let rollout = day.join(format!("rollout-2026-06-14T10-00-00-{uuid}.jsonl"));
        // A rollout with NO cwd of its own, so any link must come from the DB.
        fs::write(&rollout, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();

        // The `\\?\` verbatim prefix, as real Codex stores it, must be stripped.
        let cwd_verbatim = format!("\\\\?\\{}", project.to_string_lossy());
        let wrapped_title = format!(
            "{} Current request: Fix the login bug",
            "Embedded system instructions. ".repeat(12)
        );
        let db = home.path().join(".codex").join("state_5.sqlite");
        write_codex_threads_db(
            &db,
            &[(
                uuid,
                &wrapped_title,
                &cwd_verbatim,
                &rollout.to_string_lossy(),
            )],
        );

        // Pre-seed a session as the rollout scan would, plus a weaker index title.
        let mut sessions: BTreeMap<String, SessionBuilder> = BTreeMap::new();
        let src = DiscoverySource {
            kind: "codex_sessions".to_string(),
            label: "Codex sessions".to_string(),
            path: home.path().join(".codex").join("sessions"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        add_session_candidate(&mut sessions, &rollout, &src, &[]);
        sessions
            .get_mut(&candidate_key(&rollout))
            .unwrap()
            .display_name = Some("weaker index title".to_string());

        let source = DiscoverySource {
            kind: "codex_state".to_string(),
            label: "Codex thread state".to_string(),
            path: db.clone(),
            detail: None,
            mode: SourceMode::SqliteMetadata,
        };
        let mut candidates = BTreeMap::new();
        scan_sqlite_metadata_source(&source, &mut candidates, &mut sessions);

        let session = sessions.get(&candidate_key(&rollout)).unwrap();
        assert_eq!(
            session.display_name.as_deref(),
            Some("Fix the login bug"),
            "the threads DB title must override the weaker index title"
        );
        assert!(
            session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&project)),
            "the threads DB cwd (verbatim-prefix stripped) must be linked"
        );
    }

    /// Fix #3 fallback: a state DB WITHOUT a `threads` table (older Codex) must make
    /// the schema-aware reader return `None` so the caller keeps the generic scan.
    #[test]
    fn codex_threads_reader_falls_back_when_schema_absent() {
        let home = tempdir_projectlike();
        let db = home.path().join("state_old.sqlite");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE conversations (id TEXT, preview TEXT);")
            .unwrap();
        drop(conn);
        assert!(
            read_codex_threads_index(&db).is_none(),
            "a DB without a `threads` table must fall back (None)"
        );
    }

    /// Fix #3c: the state DB is resolved by newest mtime across `<home>` and
    /// `<home>/sqlite`, so a fresh sibling copy wins over a stale one (mirrors the
    /// real machine, where `.codex\state_5.sqlite` is newer than the `sqlite\` copy).
    #[test]
    fn codex_state_db_prefers_newest_across_both_dirs() {
        let home = tempdir_projectlike();
        let codex = home.path().join(".codex");
        let sqlite_dir = codex.join("sqlite");
        fs::create_dir_all(&sqlite_dir).unwrap();
        // The registered source path is always `<codex_home>\state_5.sqlite`; the
        // resolver globs its parent AND the `sqlite\` sibling. Here the newer copy
        // lives in `sqlite\`, so it must be chosen over the registered path itself.
        let registered = codex.join("state_5.sqlite");
        let sibling = sqlite_dir.join("state_5.sqlite");
        fs::write(&registered, b"older").unwrap();
        let registered_mtime = fs::metadata(&registered).unwrap().modified().unwrap();
        // No std API sets mtime, so rewrite the sibling until the filesystem reports
        // it strictly newer (NTFS mtime resolution is ~1 ms here, so this converges
        // in a handful of writes; the cap is a safety net, never a busy spin).
        let mut attempts = 0;
        loop {
            fs::write(&sibling, b"newer").unwrap();
            let sibling_mtime = fs::metadata(&sibling).unwrap().modified().unwrap();
            if sibling_mtime > registered_mtime {
                break;
            }
            attempts += 1;
            assert!(attempts < 1_000_000, "sibling copy never became newer");
        }

        let resolved = codex_state_db_path(&registered)
            .expect("a state DB must resolve from the registered source parent");
        assert_eq!(
            candidate_key(&resolved),
            candidate_key(&sibling),
            "the newer copy must win regardless of which directory holds it"
        );
    }

    /// Fix #4: an ARCHIVED Codex rollout must take the cwd-only branch — a stray
    /// directory named only in its message body must NOT be linked as a project.
    #[test]
    fn archived_codex_rollout_ignores_stray_body_dirs() {
        let home = tempdir_projectlike();
        let cwd_proj = home.path().join("RealCwd");
        fs::create_dir_all(&cwd_proj).unwrap();
        // A real, marker-bearing dir mentioned in the body but NOT the cwd — the
        // generic branch would have linked it; the cwd-only branch must not.
        let stray = home.path().join("StrayDir");
        fs::create_dir_all(stray.join(".git")).unwrap();

        let archived_dir = home.path().join(".codex").join("archived_sessions");
        fs::create_dir_all(&archived_dir).unwrap();
        let rollout = archived_dir
            .join("rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl");
        let mut body = session_meta_line(&cwd_proj);
        body.push_str(&format!(
            "{{\"type\":\"message\",\"text\":\"see {}\"}}\n",
            stray.to_string_lossy().replace('\\', "\\\\")
        ));
        fs::write(&rollout, &body).unwrap();

        let source = DiscoverySource {
            kind: "codex_archived_sessions".to_string(),
            label: "Codex archived sessions".to_string(),
            path: archived_dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        let session = sessions
            .get(&candidate_key(&rollout))
            .expect("archived rollout must be listed");
        assert!(
            session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&cwd_proj)),
            "the archived rollout must link to its cwd"
        );
        assert!(
            !session
                .linked_project_paths
                .iter()
                .any(|p| candidate_key(p) == candidate_key(&stray)),
            "a stray dir from the message body must NOT be linked"
        );
    }

    /// Regression: titling archived Codex rollouts must not let the visible-identity
    /// dedup collapse DISTINCT conversations that merely share an auto-generated
    /// (title, cwd). Codex's own store had 27 distinct archived rollouts (27 uuids)
    /// folding to 13 title+cwd pairs; keying on the per-file rollout uuid keeps all 27.
    #[test]
    fn distinct_codex_rollouts_sharing_title_and_cwd_are_not_deduped() {
        fn archived(rollout_file: &str) -> SessionDiscoveryCandidate {
            SessionDiscoveryCandidate {
                path: format!("C:/Users/x/.codex/archived_sessions/{rollout_file}"),
                display_name: "Fix the build".to_string(),
                source_kind: "codex_archived_sessions".to_string(),
                source_label: "Codex archived sessions".to_string(),
                session_kind: "agent".to_string(),
                confidence: "medium".to_string(),
                linked_project_paths: vec!["C:/proj/app".to_string()],
                linked_registered_project_ids: Vec::new(),
                association: "unregistered_project_reference".to_string(),
                modified_ms: Some(1),
            }
        }
        let a = archived("rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl");
        let b = archived("rollout-2026-06-14T11-00-00-019d6875-29f6-7722-81f8-33b21cd1b6cd.jsonl");
        assert_ne!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&b),
            "distinct archived rollouts sharing an auto-title must stay separate"
        );
        // The SAME rollout reached twice still folds to one visible identity.
        let a_again =
            archived("rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl");
        assert_eq!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&a_again),
            "the same rollout reached via two sources must still dedupe"
        );
    }

    /// Regression: Claude Code transcripts are per-session `.jsonl` files whose filename
    /// stem is the session uuid. New code titles untitled sessions from their first user
    /// message, so two DISTINCT transcripts in the same project can share a `display_name`
    /// and links — the generic identity would then collapse them and hide a real session.
    /// Keying on the per-file uuid stem keeps distinct transcripts separate while still
    /// folding the same transcript reached via two sources.
    #[test]
    fn distinct_claude_transcripts_sharing_title_and_cwd_are_not_deduped() {
        fn transcript(file: &str) -> SessionDiscoveryCandidate {
            SessionDiscoveryCandidate {
                path: format!("C:/Users/x/.claude/projects/C--proj-app/{file}"),
                display_name: "Fix the build".to_string(),
                source_kind: "claude_code_projects".to_string(),
                source_label: "Claude Code projects".to_string(),
                session_kind: "agent".to_string(),
                confidence: "medium".to_string(),
                linked_project_paths: vec!["C:/proj/app".to_string()],
                linked_registered_project_ids: Vec::new(),
                association: "unregistered_project_reference".to_string(),
                modified_ms: Some(1),
            }
        }
        let a = transcript("019f3315-12ff-7071-8534-04fe50ed534e.jsonl");
        let b = transcript("019f3316-12ff-7071-8534-04fe50ed534f.jsonl");
        assert_ne!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&b),
            "distinct Claude transcripts sharing an auto-title must stay separate"
        );
        // The SAME transcript reached twice still folds to one visible identity.
        let a_again = transcript("019f3315-12ff-7071-8534-04fe50ed534e.jsonl");
        assert_eq!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&a_again),
            "the same Claude transcript reached via two sources must still dedupe"
        );
        // The uuid stem alone drives identity: a differing on-disk parent (e.g. the same
        // session listed under two encoded project dirs) with the same stem still folds.
        let mut a_moved = transcript("019f3315-12ff-7071-8534-04fe50ed534e.jsonl");
        a_moved.path =
            "D:/backup/.claude/projects/other/019F3315-12FF-7071-8534-04FE50ED534E.jsonl"
                .to_string();
        assert_eq!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&a_moved),
            "the same uuid stem (case-insensitive) must fold regardless of parent path"
        );
    }

    /// Fix #5: an Antigravity registry `folderUri` whose EXACT root has been deleted
    /// must resolve to nothing — never parent-walk up to a surviving `.git` parent
    /// (which would misattribute the project).
    #[test]
    fn antigravity_registry_uri_does_not_parent_walk_to_git_ancestor() {
        let home = tempdir_projectlike();
        // A `.git`-bearing parent exists; the actual project child does NOT.
        let parent = home.path().join("workspace");
        fs::create_dir_all(parent.join(".git")).unwrap();
        let deleted_root = parent.join("deleted-project");
        assert!(!deleted_root.exists());

        let uri = format!(
            "file:///{}",
            deleted_root.to_string_lossy().replace('\\', "/")
        );
        assert!(
            antigravity_registry_uri_directories(&uri).is_empty(),
            "a deleted registry root must not resolve to its surviving ancestor"
        );

        // Sanity: a URI whose exact folder DOES exist still resolves to it.
        let live = parent.join("live-project");
        fs::create_dir_all(&live).unwrap();
        let live_uri = format!("file:///{}", live.to_string_lossy().replace('\\', "/"));
        let resolved = antigravity_registry_uri_directories(&live_uri);
        assert_eq!(resolved.len(), 1);
        assert_eq!(candidate_key(&resolved[0]), candidate_key(&live));
    }

    #[test]
    fn openclaw_markers_are_ai_assisted_project_signals() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("openclaw-workspace");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("openclaw.json"), "{}").unwrap();
        fs::write(project.join("MEMORY.md"), "# Memory").unwrap();
        fs::write(project.join("SOUL.md"), "# Persona").unwrap();
        let source = DiscoverySource {
            kind: "test_openclaw".to_string(),
            label: "Test OpenClaw".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert_eq!(candidate.project_kind, "ai_assisted_project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "openclaw_config"));
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "agent_memory"));
    }

    #[test]
    fn aider_markers_are_ai_assisted_project_signals() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("aider-workspace");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(".aider.input.history"), "/add README.md").unwrap();
        fs::write(project.join(".aider.conf.yml"), "model: local").unwrap();
        let source = DiscoverySource {
            kind: "test_aider".to_string(),
            label: "Test Aider".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .next()
            .unwrap();
        assert_eq!(candidate.project_kind, "ai_assisted_project");
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "aider_input_history"));
        assert!(candidate
            .signals
            .iter()
            .any(|signal| signal.kind == "aider_config"));
    }

    #[test]
    fn marks_candidate_that_contains_registered_root() {
        let dir = tempdir().unwrap();
        let parent = dir.path().join("parent");
        let registered = parent.join("child");
        fs::create_dir_all(&registered).unwrap();
        fs::write(parent.join("README.md"), "# Parent").unwrap();
        fs::write(registered.join("README.md"), "# Child").unwrap();
        let source = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test known folder".to_string(),
            path: dir.path().to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let mut candidates = BTreeMap::new();
        scan_known_folder_source(&source, &mut candidates);
        mark_registered_state(
            &mut candidates,
            &[RegisteredRoot {
                project_id: Some(7),
                path: registered,
            }],
        );

        let candidate = candidates
            .into_values()
            .map(finalize_candidate)
            .find(|candidate| candidate.path.ends_with("parent"))
            .unwrap();
        assert_eq!(candidate.overlap_kind, "contains_registered_root");
        assert_eq!(candidate.contains_registered_roots.len(), 1);
    }

    #[test]
    #[ignore]
    fn local_discovery_smoke_prints_candidates() {
        let options = DiscoveryOptions {
            limit: 80,
            session_limit: 80,
            include_loose_sessions: true,
            include_agents: true,
            include_technical_candidates: std::env::var_os(
                "CODEHANGAR_DISCOVERY_INCLUDE_TECHNICAL",
            )
            .is_some(),
        };
        let report =
            if let Some(source_filter) = std::env::var_os("CODEHANGAR_DISCOVERY_SOURCE_KIND") {
                let source_filter = source_filter.to_string_lossy().to_ascii_lowercase();
                let started = Instant::now();
                let mut searched_locations = Vec::new();
                let mut candidates = BTreeMap::new();
                let mut sessions = BTreeMap::new();
                for source in discovery_sources() {
                    if !source.kind.to_ascii_lowercase().contains(&source_filter) {
                        continue;
                    }
                    let source_started = Instant::now();
                    eprintln!(
                        "source_start kind={} path={}",
                        source.kind,
                        source.path.display()
                    );
                    let exists = source.path.exists();
                    searched_locations.push(DiscoverySourceHit {
                        scan_limited: false,
                        conversations_may_be_missing: false,
                        ran_out_of_time: false,
                        source_kind: source.kind.clone(),
                        source_label: source.label.clone(),
                        path: display_path(&source.path),
                        exists,
                        detail: source.detail.clone(),
                    });
                    if exists {
                        scan_discovery_source(&source, &mut candidates, &mut sessions);
                    }
                    eprintln!(
                        "source_done kind={} duration_ms={} candidates={} sessions={}",
                        source.kind,
                        source_started.elapsed().as_millis(),
                        candidates.len(),
                        sessions.len()
                    );
                }
                let total_candidates = candidates.len() as u64;
                let mut candidates = candidates
                    .into_values()
                    .map(finalize_candidate)
                    .collect::<Vec<_>>();
                candidates.sort_by(|a, b| {
                    b.score.cmp(&a.score).then_with(|| {
                        a.path
                            .to_ascii_lowercase()
                            .cmp(&b.path.to_ascii_lowercase())
                    })
                });
                truncate_to_limit(&mut candidates, options.limit);
                let total_sessions = sessions.len() as u64;
                let mut sessions = finalize_sessions(sessions, &[]);
                truncate_to_limit(&mut sessions, options.session_limit);
                ProjectDiscoveryReport {
                    candidates,
                    sessions,
                    searched_locations,
                    duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                    total_candidates,
                    total_sessions,
                }
            } else {
                std::env::var_os("CODEHANGAR_DISCOVERY_SMOKE_ROOT")
                    .map(PathBuf::from)
                    .map(|root| discover_projects_in_root(&root, &[], options.clone()))
                    .unwrap_or_else(|| discover_known_projects(&[], options))
            };

        require_real_data!(
            report.total_candidates > 0 || report.total_sessions > 0,
            "local discovery found no real project candidates or sessions",
        );

        eprintln!(
            "searched={} total_candidates={} shown={} total_sessions={} sessions_shown={} duration_ms={}",
            report.searched_locations.len(),
            report.total_candidates,
            report.candidates.len(),
            report.total_sessions,
            report.sessions.len(),
            report.duration_ms
        );
        for candidate in report.candidates.iter().take(40) {
            let signals = candidate
                .signals
                .iter()
                .take(4)
                .map(|signal| signal.kind.as_str())
                .collect::<Vec<_>>()
                .join(",");
            eprintln!(
                "{} | {} | score={} | overlap={} | {} | {}",
                candidate.confidence,
                candidate.project_kind,
                candidate.score,
                candidate.overlap_kind,
                candidate.path,
                signals
            );
        }
        for session in report.sessions.iter().take(40) {
            eprintln!(
                "session | {} | {} | {} | {} | linked={}",
                session.association,
                session.session_kind,
                session.source_label,
                session.display_name,
                session.linked_project_paths.join(";")
            );
        }

        assert!(report.duration_ms < 15 * 60 * 1_000);
    }

    #[test]
    #[ignore = "depends on the local user's real OpenCode installation"]
    fn real_opencode_store_discovers_and_renders_one_session_without_logging_content() {
        let source = discovery_sources()
            .into_iter()
            .find(|source| source.mode == SourceMode::OpenCodeState && source.path.is_file());
        require_real_data!(
            source.is_some(),
            "an installed OpenCode state database is unavailable",
        );
        let source = source.expect("OpenCode source checked by require_real_data");
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_opencode_state_source(&source, &mut candidates, &mut sessions);
        assert!(
            !candidates.is_empty(),
            "OpenCode project rows resolve locally"
        );
        let session = sessions
            .into_values()
            .next()
            .expect("at least one OpenCode session");
        let fragment = session
            .path
            .to_string_lossy()
            .rsplit_once('#')
            .map(|(_, fragment)| fragment.to_string())
            .expect("OpenCode session fragment");
        let session_id = fragment
            .strip_prefix("opencode-session=")
            .expect("OpenCode session id");
        let (transcript, _) = opencode_session_transcript_window(
            &source.path,
            session_id,
            OPENCODE_TRANSCRIPT_MAX_BYTES,
            false,
        )
        .expect("read one OpenCode transcript");
        assert!(
            !transcript.is_empty(),
            "selected conversation has renderable text"
        );
        assert!(transcript.len() <= OPENCODE_TRANSCRIPT_MAX_BYTES);
    }

    /// Real-data completeness breakdown (`--ignored --nocapture`): the FULL discovery
    /// report (not the 40-line print cap), aggregated by session app/kind/association
    /// and by candidate source, so a human can confirm every app + Hermes + loose are
    /// represented. Asserts the major session kinds (Codex/Claude/Antigravity/Hermes/
    /// Cursor) and loose sessions are all present.
    #[test]
    #[ignore = "depends on the local user's real AI app data"]
    fn discovery_completeness_breakdown() {
        let options = DiscoveryOptions {
            limit: 5000,
            session_limit: 5000,
            include_loose_sessions: true,
            include_agents: true,
            include_technical_candidates: true,
        };
        let report = discover_known_projects(&[], options);
        require_real_data!(
            !report.sessions.is_empty(),
            "the configured AI app stores produced no real sessions",
        );
        let mut by_kind: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut by_assoc: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for s in &report.sessions {
            *by_kind.entry(s.session_kind.clone()).or_default() += 1;
            *by_assoc.entry(s.association.clone()).or_default() += 1;
        }
        let mut by_source: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut by_project_kind: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for c in &report.candidates {
            *by_project_kind.entry(c.project_kind.clone()).or_default() += 1;
            for s in &c.source_kinds {
                *by_source.entry(s.clone()).or_default() += 1;
            }
        }
        eprintln!(
            "== DISCOVERY COMPLETENESS == candidates={} sessions={} sources_searched={}",
            report.candidates.len(),
            report.sessions.len(),
            report.searched_locations.len()
        );
        eprintln!("-- sessions by kind --");
        for (k, n) in &by_kind {
            eprintln!("  {n:>4}  {k}");
        }
        eprintln!("-- sessions by association --");
        for (k, n) in &by_assoc {
            eprintln!("  {n:>4}  {k}");
        }
        eprintln!("-- candidates by project_kind --");
        for (k, n) in &by_project_kind {
            eprintln!("  {n:>4}  {k}");
        }
        eprintln!("-- candidate source_kinds (top by count) --");
        let mut srcs: Vec<_> = by_source.into_iter().collect();
        srcs.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        for (k, n) in srcs.iter().take(30) {
            eprintln!("  {n:>4}  {k}");
        }
        let kinds_lower: Vec<String> = by_kind.keys().map(|k| k.to_ascii_lowercase()).collect();
        let has = |needle: &str| kinds_lower.iter().any(|k| k.contains(needle));
        assert!(has("chatgpt"), "ChatGPT sessions present");
        assert!(has("claude"), "Claude sessions present");
        assert!(has("opencode"), "OpenCode sessions present");
        assert!(has("oh my pi"), "Oh My Pi sessions present");
        assert!(
            has("antigravity") || has("gemini"),
            "Antigravity sessions present"
        );
        // Hermes/NemoClaw live primarily inside WSL, which is gated OFF by default,
        // so their sessions only appear when a Windows-side state store exists or
        // the WSL scan is enabled. Assert their presence ONLY under those
        // conditions; the Codex/Claude/Antigravity assertions above stay strict.
        let windows_hermes_store_present = discovery_sources()
            .into_iter()
            .any(|source| source.mode == SourceMode::HermesState && source.path.is_file());
        if windows_hermes_store_present || wsl_scan_enabled() {
            assert!(
                has("hermes") || has("nemoclaw"),
                "Hermes sessions present (Windows store present or WSL gate on)"
            );
        }
        assert!(
            by_assoc.keys().any(|a| a == "loose_session"),
            "loose sessions present (isolated conversations)"
        );
    }

    fn write_synthetic_opencode_db(path: &Path, project: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE project (\
                 id TEXT PRIMARY KEY, worktree TEXT, time_updated INTEGER\
             );\
             CREATE TABLE project_directory (\
                 project_id TEXT, directory TEXT\
             );\
             CREATE TABLE session (\
                 id TEXT PRIMARY KEY, project_id TEXT, directory TEXT, title TEXT,\
                 time_created INTEGER, time_updated INTEGER\
             );\
             CREATE TABLE message (\
                 id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER,\
                 time_updated INTEGER, data TEXT\
             );\
             CREATE TABLE part (\
                 id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT,\
                 time_created INTEGER, time_updated INTEGER, data TEXT\
             );",
        )
        .unwrap();
        let project_path = project.to_string_lossy().to_string();
        conn.execute(
            "INSERT INTO project (id, worktree, time_updated) VALUES ('project-1', ?1, 2000)",
            [&project_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO project_directory (project_id, directory) VALUES ('project-1', ?1)",
            [&project_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session (id, project_id, directory, title, time_created, time_updated) \
             VALUES ('session-1', 'project-1', ?1, 'Implementar pesquisa incremental', 1000, 2000)",
            [&project_path],
        )
        .unwrap();
        for (id, role, time) in [
            ("message-1", "user", 1000_i64),
            ("message-2", "assistant", 2000),
        ] {
            let data = serde_json::json!({"role": role, "time": {"created": time}}).to_string();
            conn.execute(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) \
                 VALUES (?1, 'session-1', ?2, ?2, ?3)",
                rusqlite::params![id, time, data],
            )
            .unwrap();
        }
        for (id, message_id, time, data) in [
            (
                "part-1",
                "message-1",
                1000_i64,
                serde_json::json!({"type": "text", "text": "primeira pergunta"}),
            ),
            (
                "part-2",
                "message-2",
                2000_i64,
                serde_json::json!({"type": "reasoning", "text": "raciocinio privado"}),
            ),
            (
                "part-3",
                "message-2",
                2001_i64,
                serde_json::json!({"type": "text", "text": "resposta final"}),
            ),
        ] {
            conn.execute(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
                 VALUES (?1, ?2, 'session-1', ?3, ?3, ?4)",
                rusqlite::params![id, message_id, time, data.to_string()],
            )
            .unwrap();
        }
    }

    #[test]
    fn opencode_state_discovers_registered_project_and_named_session() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("open-code-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Project").unwrap();
        let store = dir.path().join("opencode.db");
        write_synthetic_opencode_db(&store, &project);
        let source = DiscoverySource {
            kind: "opencode_state".to_string(),
            label: "OpenCode projects and conversations".to_string(),
            path: store,
            detail: None,
            mode: SourceMode::OpenCodeState,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_opencode_state_source(&source, &mut candidates, &mut sessions);

        let candidates = candidates
            .into_values()
            .map(finalize_candidate)
            .collect::<Vec<_>>();
        assert!(candidates.iter().any(|candidate| {
            same_path(Path::new(&candidate.path), &project)
                && candidate
                    .source_kinds
                    .iter()
                    .any(|kind| kind == "opencode_state")
        }));
        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "Implementar pesquisa incremental");
        assert_eq!(sessions[0].session_kind, "OpenCode");
        assert!(sessions[0].path.contains("#opencode-session=session-1"));
        assert!(sessions[0]
            .linked_project_paths
            .iter()
            .any(|path| same_path(Path::new(path), &project)));
    }

    #[test]
    fn opencode_preview_reads_only_text_parts_in_chronological_order() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("preview-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Project").unwrap();
        let store = dir.path().join("opencode.db");
        write_synthetic_opencode_db(&store, &project);

        let (transcript, truncated) = opencode_session_transcript_window(
            &store,
            "session-1",
            OPENCODE_TRANSCRIPT_MAX_BYTES,
            false,
        )
        .expect("OpenCode transcript");
        assert!(!truncated);
        assert!(
            transcript.find("primeira pergunta").unwrap()
                < transcript.find("resposta final").unwrap()
        );
        assert!(!transcript.contains("raciocinio privado"));
        assert!(opencode_session_transcript_window(
            &store,
            "another-session",
            OPENCODE_TRANSCRIPT_MAX_BYTES,
            false,
        )
        .is_some_and(|(text, _)| text.is_empty()));
    }

    #[test]
    fn omp_jsonl_uses_title_and_authoritative_session_cwd() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("omp-project");
        let sessions_dir = dir.path().join(".omp").join("agent").join("sessions");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&sessions_dir).unwrap();
        fs::write(project.join("README.md"), "# OMP project").unwrap();
        let transcript = sessions_dir.join("session-omp.jsonl");
        fs::write(
            &transcript,
            format!(
                "{}\n{}\n{}\n",
                serde_json::json!({"type": "title", "title": "Rever o scanner"}),
                serde_json::json!({"type": "session", "id": "omp-1", "cwd": project}),
                serde_json::json!({"type": "message", "message": {"role": "user", "content": "olá"}}),
            ),
        )
        .unwrap();
        let source = DiscoverySource {
            kind: "omp_sessions".to_string(),
            label: "Oh My Pi conversations".to_string(),
            path: sessions_dir,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_metadata_file(&transcript, &source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].display_name, "Rever o scanner");
        assert_eq!(sessions[0].session_kind, "Oh My Pi");
        assert!(sessions[0]
            .linked_project_paths
            .iter()
            .any(|path| same_path(Path::new(path), &project)));
    }

    #[test]
    fn opencode_and_omp_roots_flow_into_project_app_attribution() {
        let dir = tempdir_projectlike();
        let opencode_project = dir.path().join("opencode-only");
        let omp_project = dir.path().join("omp-only");
        let shared_project = dir.path().join("shared-project");
        for project in [&opencode_project, &omp_project, &shared_project] {
            fs::create_dir_all(project).unwrap();
            fs::write(project.join("README.md"), "# Project").unwrap();
        }

        let store = dir.path().join("opencode.db");
        write_synthetic_opencode_db(&store, &opencode_project);
        let conn = Connection::open(&store).unwrap();
        conn.execute(
            "INSERT INTO project_directory (project_id, directory) VALUES ('project-2', ?1)",
            [shared_project.to_string_lossy().to_string()],
        )
        .unwrap();
        drop(conn);

        let sessions_dir = dir.path().join(".omp").join("agent").join("sessions");
        let nested_sessions = sessions_dir.join("2026").join("08");
        fs::create_dir_all(&nested_sessions).unwrap();
        for (name, project) in [
            ("omp-only.jsonl", &omp_project),
            ("shared.jsonl", &shared_project),
        ] {
            fs::write(
                nested_sessions.join(name),
                format!(
                    "{}\n{}\n",
                    serde_json::json!({"type": "title", "title": "Bounded attribution"}),
                    serde_json::json!({"type": "session", "cwd": project})
                ),
            )
            .unwrap();
        }
        // Sidecars are not conversations and must not contribute cwd roots.
        fs::write(
            sessions_dir.join("sidecar.log"),
            serde_json::json!({"cwd": dir.path().join("not-a-project")}).to_string(),
        )
        .unwrap();

        let opencode_roots = opencode_project_roots_from_store(&store);
        let omp_roots = omp_project_roots_from_sessions(&sessions_dir);
        let opencode_keys = opencode_roots
            .iter()
            .map(|path| candidate_key(path))
            .collect::<BTreeSet<_>>();
        let omp_keys = omp_roots
            .iter()
            .map(|path| candidate_key(path))
            .collect::<BTreeSet<_>>();
        assert_eq!(opencode_keys.len(), 2);
        assert!(opencode_keys.contains(&candidate_key(&opencode_project)));
        assert!(opencode_keys.contains(&candidate_key(&shared_project)));
        assert_eq!(omp_keys.len(), 2);
        assert!(omp_keys.contains(&candidate_key(&omp_project)));
        assert!(omp_keys.contains(&candidate_key(&shared_project)));

        let mut owners = RegistryOwners::new();
        record_precomputed_app_roots(&mut owners, &[], &[], &opencode_roots, &omp_roots);
        let mut states = std::collections::HashMap::new();
        apply_project_app_attribution(&mut states, finish_registry_owners(owners));

        let opencode_state = states.get(&candidate_key(&opencode_project)).unwrap();
        assert_eq!(opencode_state.app.as_deref(), Some("opencode"));
        assert_eq!(opencode_state.apps, ["opencode"]);
        let omp_state = states.get(&candidate_key(&omp_project)).unwrap();
        assert_eq!(omp_state.app.as_deref(), Some("omp"));
        assert_eq!(omp_state.apps, ["omp"]);
        let shared_state = states.get(&candidate_key(&shared_project)).unwrap();
        assert_eq!(shared_state.app.as_deref(), Some("opencode"));
        assert_eq!(shared_state.apps, ["omp", "opencode"]);
    }

    // --- Antigravity conversation `.db` protobuf scanning ----------------------

    /// Append a base-128 varint, little-endian groups of 7 bits.
    fn push_varint(buf: &mut Vec<u8>, mut value: u64) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            buf.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    /// Encode one length-delimited (wire type 2) field with the given field number.
    fn push_len_delimited(buf: &mut Vec<u8>, field: u64, payload: &[u8]) {
        push_varint(buf, (field << 3) | 2);
        push_varint(buf, payload.len() as u64);
        buf.extend_from_slice(payload);
    }

    #[test]
    fn protobuf_scanner_extracts_top_level_and_nested_strings() {
        // field 1: a top-level string; field 2: a sub-message whose field 1 is a
        // nested string; field 3: a varint (must be skipped, not misread).
        let mut inner = Vec::new();
        push_len_delimited(&mut inner, 1, "nested resposta em português".as_bytes());
        let mut msg = Vec::new();
        push_len_delimited(&mut msg, 1, "hello world prompt".as_bytes());
        push_len_delimited(&mut msg, 2, &inner);
        push_varint(&mut msg, 3 << 3); // field 3, wire type 0 (varint)
        push_varint(&mut msg, 123_456);

        let fragments = extract_protobuf_text_fragments(&msg);
        assert!(
            fragments.iter().any(|f| f == "hello world prompt"),
            "top-level string recovered: {fragments:?}"
        );
        assert!(
            fragments
                .iter()
                .any(|f| f == "nested resposta em português"),
            "nested string recovered: {fragments:?}"
        );
    }

    #[test]
    fn protobuf_scanner_is_bounded_and_never_panics_on_garbage() {
        // Truncated length prefix and random bytes must degrade, not panic.
        let garbage = [0x0a, 0xff, 0xff, 0xff, 0x01, 0x02, 0x03];
        let _ = extract_protobuf_text_fragments(&garbage);
        let random: Vec<u8> = (0..512u32)
            .map(|i| (i.wrapping_mul(37) & 0xff) as u8)
            .collect();
        let _ = extract_protobuf_text_fragments(&random);
    }

    #[test]
    fn protobuf_scanner_survives_oversized_length_field() {
        // A length-delimited field claiming u64::MAX bytes must not overflow the
        // `idx + len` bounds math and panic the slice — it must degrade cleanly.
        let mut blob = vec![0x0a]; // field 1, wire type 2 (length-delimited)
                                   // 10-byte varint that decodes to u64::MAX.
        blob.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]);
        blob.extend_from_slice(&[0x41, 0x42]); // a couple of trailing bytes
        assert!(extract_protobuf_text_fragments(&blob).is_empty());
    }

    /// Build a minimal Antigravity-shaped conversation database: a `steps` table
    /// with `idx` + `step_payload`, each payload a protobuf carrying one string.
    fn write_synthetic_conversation_db(path: &Path, messages: &[(i64, &str)]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, step_payload BLOB);",
        )
        .unwrap();
        for (idx, text) in messages {
            let mut payload = Vec::new();
            push_len_delimited(&mut payload, 5, text.as_bytes());
            conn.execute(
                "INSERT INTO steps (idx, step_type, step_payload) VALUES (?1, 0, ?2)",
                rusqlite::params![idx, payload],
            )
            .unwrap();
        }
    }

    #[test]
    fn antigravity_transcript_recovers_steps_in_chronological_order() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("conv.db");
        write_synthetic_conversation_db(
            &db,
            &[
                (1, "first user prompt"),
                (2, "assistant reply about upscaling"),
                (3, "final step Kit Gratis"),
            ],
        );

        let (transcript, truncated) =
            antigravity_conversation_transcript(&db, ANTIGRAVITY_TRANSCRIPT_MAX_BYTES)
                .expect("transcript recovered");
        assert!(!truncated, "small conversation fits without truncation");
        assert!(transcript.contains("first user prompt"));
        assert!(transcript.contains("final step Kit Gratis"));
        // Oldest-first ordering: step 1 appears before step 3.
        let first = transcript.find("first user prompt").unwrap();
        let last = transcript.find("final step Kit Gratis").unwrap();
        assert!(first < last, "steps presented chronologically");
    }

    #[test]
    fn antigravity_session_title_uses_first_human_text_instead_of_uuid() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("801625f7-88ea-4a22-a80a-7c3114bc7c25.db");
        write_synthetic_conversation_db(
            &db,
            &[
                (1, "command(git status)"),
                (2, "Cria uma nova branch sem alterar o codigo"),
                (3, "Branch criada"),
            ],
        );

        assert_eq!(
            antigravity_conversation_display_name(&db).as_deref(),
            Some("Cria uma nova branch sem alterar o codigo")
        );
    }

    #[test]
    fn antigravity_transcript_truncates_and_keeps_newest_when_over_cap() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("conv.db");
        write_synthetic_conversation_db(
            &db,
            &[
                (1, "oldest message that should be dropped"),
                (2, "middle message"),
                (3, "newest message must survive"),
            ],
        );

        // Cap that fits only one step's worth of text forces truncation.
        let (transcript, truncated) = antigravity_conversation_transcript(&db, 40)
            .expect("transcript recovered under tight cap");
        assert!(truncated, "older history dropped to fit the cap");
        assert!(
            transcript.contains("newest message must survive"),
            "the newest step is always kept: {transcript:?}"
        );
        assert!(
            !transcript.contains("oldest message that should be dropped"),
            "the oldest step is dropped first"
        );
    }

    /// Write a synthetic conversation `.db` whose `trajectory_metadata_blob` row
    /// `id='main'` holds `data` = the given bytes (the per-conversation fallback
    /// source).
    fn write_synthetic_metadata_blob_db(path: &Path, data: &[u8]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trajectory_metadata_blob (id, data) VALUES ('main', ?1)",
            rusqlite::params![data],
        )
        .unwrap();
    }

    #[test]
    fn antigravity_db_blob_fallback_resolves_single_project() {
        let dir = tempdir().unwrap();
        // A real, existing project dir the conversation belongs to.
        let project = dir.path().join("my-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "ctx").unwrap();
        // The metadata blob embeds the one folderUri (real Antigravity stores it as
        // a percent-encoded `file://` string inside the protobuf bytes).
        let blob = format!(
            "\x0a\x1bfile:///{}",
            project.to_string_lossy().replace('\\', "/")
        );

        let convo_dir = dir
            .path()
            .join(".gemini")
            .join("antigravity")
            .join("conversations");
        fs::create_dir_all(&convo_dir).unwrap();
        // UUID is absent from the (empty) proto map, so resolution uses the blob.
        let db = convo_dir.join("abc.db");
        write_synthetic_metadata_blob_db(&db, blob.as_bytes());

        let empty: AntigravityProtoMap = BTreeMap::new();
        let resolved = antigravity_conversation_projects(&db, &empty);
        assert!(
            resolved.iter().any(|p| same_path(p, &project)),
            "blob fallback resolved single project: {resolved:?}"
        );
    }

    #[test]
    fn antigravity_db_blob_fallback_outside_of_project_is_loose() {
        let dir = tempdir().unwrap();
        let convo_dir = dir
            .path()
            .join(".gemini")
            .join("antigravity")
            .join("conversations");
        fs::create_dir_all(&convo_dir).unwrap();
        let db = convo_dir.join("loose.db");
        // No folderUri, only the loose marker -> no links.
        write_synthetic_metadata_blob_db(&db, b"\x12\x12outside-of-project");

        let empty: AntigravityProtoMap = BTreeMap::new();
        assert!(antigravity_conversation_projects(&db, &empty).is_empty());
    }

    /// Percent-encode a path as a `file://` URI the way Antigravity's per-project
    /// registry stores it: drive colon as `%3A`, spaces as `%20`, separators as `/`.
    /// Lets the roots reader prove it decodes `%3A`→`:` and `%20`→space identically
    /// to `read_gemini_project_registry`.
    #[cfg(test)]
    fn gemini_folder_uri_percent_encoded(path: &Path) -> String {
        let forward = path.to_string_lossy().replace('\\', "/");
        let encoded = forward.replace(':', "%3A").replace(' ', "%20");
        format!("file:///{encoded}")
    }

    #[test]
    fn gemini_project_roots_for_uuid_collects_all_existing_roots() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let uuid = "00000000-0000-0000-0000-000000000000";

        // Two roots that exist on disk: one exercising the `%3A` drive-colon decode,
        // one exercising the `%20` space decode (and the nested gitFolder shape).
        let with_colon = home.join("Example").join("SubA");
        fs::create_dir_all(&with_colon).unwrap();
        let with_space = home.join("New folder");
        fs::create_dir_all(&with_space).unwrap();
        // A root listed in the registry but NOT present on disk: an offline external
        // drive, mirroring ExampleProj's real `…\New folder\ExampleProj` on a
        // disconnected `H:`/`G:`. An absent drive letter means none of its ancestors
        // exist either, so the shared `file://`-decoder (which walks up to the nearest
        // existing dir) surfaces nothing for it.
        let missing = PathBuf::from("Z:\\offline\\New folder\\ExampleProj");

        write_gemini_project(
            home,
            uuid,
            "ExampleProj",
            serde_json::json!({
                "projectResources": {
                    "resources": [
                        { "folderUri": gemini_folder_uri_percent_encoded(&with_colon) },
                        { "gitFolder": { "folderUri": gemini_folder_uri_percent_encoded(&with_space) } },
                        { "folderUri": gemini_folder_uri_percent_encoded(&missing) },
                    ]
                }
            }),
        );

        let roots = gemini_project_roots_for_uuid(home, uuid);
        assert!(
            roots.iter().any(|p| same_path(p, &with_colon)),
            "%3A-encoded existing root must decode and be returned, got {roots:?}"
        );
        assert!(
            roots.iter().any(|p| same_path(p, &with_space)),
            "%20-encoded nested gitFolder root must decode and be returned, got {roots:?}"
        );
        assert!(
            !roots.iter().any(|p| same_path(p, &missing)),
            "a non-existent listed root must be skipped, got {roots:?}"
        );
        assert_eq!(
            roots.len(),
            2,
            "only the two existing roots, deduped: {roots:?}"
        );
    }

    #[test]
    fn antigravity_conversation_links_all_project_roots() {
        // The ExampleProj case: the proto pins the conversation to a folderUri that no
        // longer exists on disk (a disconnected external drive), yet the project's OWN
        // registry lists a root that DOES exist (the registered Code Hangar root).
        // The conversation must still link to that existing root.
        let dir = tempdir().unwrap();
        let home = dir.path();
        let uuid = "00000000-0000-0000-0000-000000000000";

        let existing_root = home.join("Example").join("SubA");
        fs::create_dir_all(&existing_root).unwrap();
        // An absent drive letter: the proto folderUri (and the same root in the
        // registry) is offline with no existing ancestor, so nothing surfaces for it
        // — exactly the real ExampleProj `…\New folder\ExampleProj` external-drive
        // situation.
        let disconnected = PathBuf::from("Z:\\offline\\New folder\\ExampleProj");

        write_gemini_project(
            home,
            uuid,
            "ExampleProj",
            serde_json::json!({
                "projectResources": {
                    "resources": [
                        { "folderUri": gemini_folder_uri_percent_encoded(&existing_root) },
                        { "folderUri": gemini_folder_uri_percent_encoded(&disconnected) },
                    ]
                }
            }),
        );

        // Proto resolves the conversation to the disconnected folderUri (not is_dir).
        let mut map: AntigravityProtoMap = BTreeMap::new();
        map.insert(
            uuid.to_string(),
            AntigravityResolution::Project {
                path: disconnected.clone(),
                project_uuid: uuid.to_string(),
            },
        );

        let convo_dir = home
            .join(".gemini")
            .join("antigravity")
            .join("conversations");
        fs::create_dir_all(&convo_dir).unwrap();
        let db = convo_dir.join(format!("{uuid}.db"));

        let links = antigravity_conversation_projects_in(&db, &map, Some(home));
        assert!(
            links.iter().any(|p| same_path(p, &existing_root)),
            "conversation must link the project's existing registry root even though \
             the proto folderUri is offline, got {links:?}"
        );
        assert!(
            !links.iter().any(|p| same_path(p, &disconnected)),
            "the offline proto folderUri must not be linked, got {links:?}"
        );
        assert_eq!(
            links.len(),
            1,
            "only the single existing root links (offline roots drop out): {links:?}"
        );
    }

    /// Real-data smoke test against the user's actual WWS conversation database.
    /// Ignored by default (machine-specific path); run explicitly with
    /// `cargo test -p hangar-discovery -- --ignored real_antigravity_wws`.
    /// Proves the scanner recovers the genuinely latest conversation: the newest
    /// steps mention the recent WWS upscaling topic.
    #[test]
    #[ignore = "depends on the local user's real Antigravity data"]
    fn real_antigravity_wws_tail_mentions_latest_topic() {
        // The conversation database comes from CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB. The shared
        // requirement guard keeps an ad-hoc invocation optional and makes RealData fail closed.
        let db = std::env::var_os("CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB").map(PathBuf::from);
        require_real_data!(
            db.as_ref().is_some_and(|db| db.is_file()),
            "set CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB to the real WWS Antigravity conversation .db file",
        );
        let db = db.expect("WWS database checked by require_real_data");
        let db = db.as_path();
        let (transcript, _truncated) =
            antigravity_conversation_transcript(db, ANTIGRAVITY_TRANSCRIPT_MAX_BYTES)
                .expect("recovered transcript from real WWS conversation");
        // Never print real transcript content: this test proves the bounded
        // reader structurally without leaking conversations into build logs.
        let lower = transcript.to_lowercase();
        assert!(
            lower.contains("upscaling")
                || lower.contains("kit gratis")
                || lower.contains("kit grátis")
                || lower.contains("contracapa")
                || lower.contains("processamento"),
            "newest steps mention the recent WWS upscaling topic"
        );
    }

    #[test]
    fn antigravity_transcript_degrades_when_no_steps_table() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("conv.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE other (id INTEGER);")
            .unwrap();
        drop(conn);
        // No `steps` table -> None (caller falls back), never panics.
        assert!(
            antigravity_conversation_transcript(&db, ANTIGRAVITY_TRANSCRIPT_MAX_BYTES).is_none()
        );
        // No `trajectory_metadata_blob` table -> loose (no links), never panics.
        let empty: AntigravityProtoMap = BTreeMap::new();
        assert!(antigravity_conversation_projects(&db, &empty).is_empty());
    }

    #[test]
    fn antigravity_conversation_db_is_listed_and_scanned_as_session() {
        let dir = tempdir().unwrap();
        let convo_dir = dir
            .path()
            .join(".gemini")
            .join("antigravity")
            .join("conversations");
        fs::create_dir_all(&convo_dir).unwrap();
        let db = convo_dir.join("7f69ea34.db");
        write_synthetic_conversation_db(&db, &[(1, "olá mundo conversa")]);

        let source = DiscoverySource {
            kind: "gemini_antigravity_conversations".to_string(),
            label: "Antigravity conversations".to_string(),
            path: convo_dir.clone(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_metadata_file(&db, &source, &mut candidates, &mut sessions);

        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1, "the .db is surfaced as the session");
        assert_eq!(sessions[0].display_name, "olá mundo conversa");
        assert_eq!(sessions[0].session_kind, "Antigravity");
        assert_eq!(sessions[0].association, "loose_session");
    }

    /// Hand-encode one summary record: field 1 = uuid, field 2 = summary message
    /// whose field 17 = project-info message carrying field 7 = folderUri and
    /// field 18 = project uuid / "outside-of-project". Mirrors the on-disk wire
    /// shape verified in `agyhub_summaries_proto.pb`.
    fn encode_antigravity_record(
        uuid: &str,
        folder_uri: Option<&str>,
        project_uuid: &str,
    ) -> Vec<u8> {
        let mut project_info = Vec::new();
        if let Some(uri) = folder_uri {
            push_len_delimited(&mut project_info, 7, uri.as_bytes());
        }
        push_len_delimited(&mut project_info, 18, project_uuid.as_bytes());
        let mut summary = Vec::new();
        // A couple of unrelated scalar/string fields to prove the walker skips them.
        push_varint(&mut summary, 2 << 3); // field 2, varint
        push_varint(&mut summary, 6);
        push_len_delimited(&mut summary, 1, b"Some conversation title");
        push_len_delimited(&mut summary, 17, &project_info);
        let mut record = Vec::new();
        push_len_delimited(&mut record, 1, uuid.as_bytes());
        push_len_delimited(&mut record, 2, &summary);
        record
    }

    /// Wrap records as the top-level repeated field 1 (the proto's outer shape).
    fn encode_antigravity_proto(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for record in records {
            push_len_delimited(&mut out, 1, record);
        }
        out
    }

    #[test]
    fn antigravity_proto_parse_extracts_project_and_loose() {
        let proto = encode_antigravity_proto(&[
            encode_antigravity_record(
                "11111111-1111-4111-8111-111111111111",
                Some("file:///c%3A/Work/CodeHangar"),
                "5e0a3a20-1fd9-4466-9947-4c475e3f5dfe",
            ),
            // Loose: project uuid is the literal sentinel, folderUri absent.
            encode_antigravity_record(
                "22222222-2222-4222-8222-222222222222",
                None,
                "outside-of-project",
            ),
        ]);

        let dir = tempdir().unwrap();
        let path = dir.path().join("agyhub_summaries_proto.pb");
        fs::write(&path, &proto).unwrap();
        let map = parse_antigravity_proto_map(&path);

        assert_eq!(
            map.get("11111111-1111-4111-8111-111111111111"),
            Some(&AntigravityResolution::Project {
                path: PathBuf::from("C:\\Work\\CodeHangar"),
                project_uuid: "5e0a3a20-1fd9-4466-9947-4c475e3f5dfe".to_string(),
            }),
            "percent-decoded folderUri -> Windows path"
        );
        assert_eq!(
            map.get("22222222-2222-4222-8222-222222222222"),
            Some(&AntigravityResolution::Loose),
            "outside-of-project sentinel -> loose"
        );
    }

    #[test]
    fn antigravity_proto_parse_treats_sentinel_with_stray_uri_as_loose() {
        // Even if a folderUri is somehow present, the explicit sentinel wins: loose.
        let proto = encode_antigravity_proto(&[encode_antigravity_record(
            "33333333-3333-4333-8333-333333333333",
            Some("file:///c%3A/Work/CodeHangar"),
            "outside-of-project",
        )]);
        let dir = tempdir().unwrap();
        let path = dir.path().join("agyhub_summaries_proto.pb");
        fs::write(&path, &proto).unwrap();
        let map = parse_antigravity_proto_map(&path);
        assert_eq!(
            map.get("33333333-3333-4333-8333-333333333333"),
            Some(&AntigravityResolution::Loose)
        );
    }

    #[test]
    fn antigravity_proto_parse_truncated_is_defensive() {
        // A record cut mid-field must not panic; whatever parsed cleanly is kept.
        let good = encode_antigravity_record(
            "44444444-4444-4444-8444-444444444444",
            Some("file:///c%3A/Work/CodeHangar"),
            "abc",
        );
        let mut proto = encode_antigravity_proto(&[good]);
        // Append a bogus length-delimited record claiming more bytes than remain.
        push_varint(&mut proto, 1 << 3 | 2); // field 1, wire type 2
        push_varint(&mut proto, 9999); // length far past EOF
        proto.extend_from_slice(b"short");

        let dir = tempdir().unwrap();
        let path = dir.path().join("agyhub_summaries_proto.pb");
        fs::write(&path, &proto).unwrap();
        let map = parse_antigravity_proto_map(&path);
        // The first, well-formed record still resolves.
        assert!(matches!(
            map.get("44444444-4444-4444-8444-444444444444"),
            Some(AntigravityResolution::Project { .. })
        ));
    }

    #[test]
    fn antigravity_current_keys_collects_project_paths_only() {
        // Two project-anchored conversations (one repeated path) + one loose. The
        // current set holds the project path keys, deduped, and excludes the loose.
        let proto = encode_antigravity_proto(&[
            encode_antigravity_record(
                "11111111-1111-4111-8111-111111111111",
                Some("file:///d%3A/Example"),
                "proj-a",
            ),
            encode_antigravity_record(
                "22222222-2222-4222-8222-222222222222",
                Some("file:///d%3A/Example"),
                "proj-a",
            ),
            encode_antigravity_record(
                "33333333-3333-4333-8333-333333333333",
                None,
                "outside-of-project",
            ),
        ]);
        let dir = tempdir().unwrap();
        let path = dir.path().join("agyhub_summaries_proto.pb");
        fs::write(&path, &proto).unwrap();
        let map = parse_antigravity_proto_map(&path);

        let keys = antigravity_current_keys_from_map(&map);
        // D:\Example does not exist in the test env, but the key is still recorded
        // (currentness does not require the dir to exist).
        assert!(keys.contains(&candidate_key(Path::new("D:\\Example"))));
        assert_eq!(keys.len(), 1, "deduped, loose excluded");
    }

    #[test]
    fn claude_current_keys_reads_last_session_modified() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let active = home.join("ActiveProj");
        let never = home.join("NeverOpened");
        let claude = serde_json::json!({
            "projects": {
                active.to_string_lossy(): { "lastSessionModified": 1779069092161i64 },
                never.to_string_lossy(): { "history": [] },
            }
        });
        fs::write(home.join(".claude.json"), claude.to_string()).unwrap();

        let keys = claude_current_project_keys_in(home);
        assert!(
            keys.contains(&candidate_key(&active)),
            "a project with lastSessionModified is current"
        );
        assert!(
            !keys.contains(&candidate_key(&never)),
            "a project without lastSessionModified is not current"
        );
    }

    #[test]
    fn registry_app_specificity_prefers_most_deliberate_owner() {
        // Authoritative/project registries beat session-only cwd attribution.
        assert!(registry_app_specificity("antigravity") > registry_app_specificity("cursor"));
        assert!(registry_app_specificity("cursor") > registry_app_specificity("opencode"));
        assert!(registry_app_specificity("opencode") > registry_app_specificity("codex"));
        assert!(registry_app_specificity("codex") > registry_app_specificity("claude_code"));
        assert_eq!(
            registry_app_specificity("omp"),
            registry_app_specificity("claude_code")
        );
        assert!(registry_app_specificity("claude_code") > registry_app_specificity("unknown"));
        // The internal claude id is surfaced as the public "claude" label.
        assert_eq!(registry_app_label("claude_code"), "claude");
        assert_eq!(registry_app_label("antigravity"), "antigravity");
    }

    /// Real-data verification for Fix C: ExampleProj's conversation root must be in
    /// the Antigravity summaries-proto current set, so the frontend can keep it Active
    /// even though its `.pb` conversations link no parsed `.db`. The user's actual
    /// proto records the ExampleProj conversations under the `…\New folder\ExampleProj`
    /// root (a reconnected external drive — `H:`/`G:` in the registry, surfaced as
    /// whatever letter it carried when the chat happened), NOT under the `D:\Example`
    /// mirror also listed in ExampleProj's project registry — `is_current` correctly
    /// reflects WHERE the conversations happened. We assert the basename-level
    /// ExampleProj/SubB presence so the drive-letter reshuffle does not make the check
    /// brittle.
    /// Ignored by default (machine-specific); run with
    /// `cargo test -p hangar-discovery -- --ignored real_antigravity_exampleproj`.
    #[test]
    #[ignore = "depends on the local user's real Antigravity data"]
    fn real_antigravity_exampleproj_folder_is_in_current_set() {
        let proto = antigravity_summaries_proto_path();
        require_real_data!(proto.is_some(), "the home directory is unavailable");
        let proto = proto.expect("Antigravity proto path checked by require_real_data");
        require_real_data!(
            proto.is_file(),
            "the real Antigravity summaries proto is unavailable",
        );
        let map = parse_antigravity_proto_map(&proto);
        let keys = antigravity_current_keys_from_map(&map);
        eprintln!("antigravity current set has {} project keys", keys.len());
        let expected_example = map.values().find_map(|resolution| match resolution {
            AntigravityResolution::Project { path, .. } => {
                let key = candidate_key(path).replace('\\', "/");
                (key.ends_with("/new folder/exampleproj") || key.ends_with("/new folder/subb"))
                    .then(|| candidate_key(path))
            }
            AntigravityResolution::Loose => None,
        });
        require_real_data!(
            expected_example.is_some(),
            "the current Antigravity store has no ExampleProj/SubB record",
        );
        let expected_example =
            expected_example.expect("ExampleProj record checked by require_real_data");
        // ExampleProj spans several roots (…\New folder\ExampleProj and
        // …\New folder\SubB). Any of them being in the current set un-archives the
        // ExampleProj project.
        assert!(
            keys.contains(&expected_example),
            "an ExampleProj conversation root (…/New folder/ExampleProj or …/SubB) must \
             be in the Antigravity current set; present keys: {keys:?}"
        );
    }

    /// Real-data verification against the user's actual Antigravity summaries proto.
    /// Ignored by default (machine-specific path); run with
    /// `cargo test -p hangar-discovery -- --ignored real_antigravity_proto`.
    /// Asserts the authoritative one-conversation→one-project mapping:
    ///   * `55a16015-…` is LOOSE (was previously smeared across WWS/etc.).
    ///   * `e06064f4-…` belongs to `C:\Work\CodeHangar`.
    ///   * `81ca11de-…` belongs to the WWS folder (proto-only; its `.db` may be
    ///     absent — we assert the proto parse, not on-disk linking).
    #[test]
    #[ignore = "depends on the local user's real Antigravity data"]
    fn real_antigravity_proto_maps_conversations_to_single_projects() {
        let proto = antigravity_summaries_proto_path();
        require_real_data!(proto.is_some(), "the home directory is unavailable");
        let proto = proto.expect("Antigravity proto path checked by require_real_data");
        require_real_data!(
            proto.is_file(),
            "the real Antigravity summaries proto is unavailable",
        );
        let map = parse_antigravity_proto_map(&proto);
        eprintln!("parsed {} conversation records", map.len());

        assert_eq!(
            map.get("55a16015-e44d-4ebb-ba4b-1fcc1104e5f4"),
            Some(&AntigravityResolution::Loose),
            "55a16015 must be loose, not smeared across projects"
        );

        match map.get("e06064f4-8b06-4de3-a1de-9da4f58f4d94") {
            Some(AntigravityResolution::Project { path, .. }) => {
                assert_eq!(path, &PathBuf::from("C:\\Work\\CodeHangar"));
            }
            other => panic!("e06064f4 must map to CodeHangar, got {other:?}"),
        }

        match map.get("81ca11de-770e-4c6c-b7f0-9e8dc1533975") {
            Some(AntigravityResolution::Project { path, .. }) => {
                assert!(
                    path.to_string_lossy().replace('\\', "/").ends_with("/WWS"),
                    "81ca11de must map to the WWS folder, got {}",
                    path.display()
                );
            }
            other => panic!("81ca11de must map to WWS, got {other:?}"),
        }

        // End-to-end through the resolver: the loose conversation's live `.db`
        // resolves to None (no project), even though its step payloads mention many
        // folders. Only assert when that `.db` is actually present.
        let loose_db = proto
            .with_file_name("conversations")
            .join("55a16015-e44d-4ebb-ba4b-1fcc1104e5f4.db");
        if loose_db.is_file() {
            assert!(
                antigravity_conversation_projects(&loose_db, &map).is_empty(),
                "loose conversation resolves to no project"
            );
        }
    }

    /// Real-data verification of the ExampleProj session-linking fix: at least one
    /// real Antigravity conversation must now link to the registered ExampleProj root
    /// `D:\Example\SubA` via the project's own registry, even though that
    /// conversation's proto folderUri points at a (frequently offline) external-drive
    /// `…\New folder\ExampleProj`. Iterates every
    /// `~/.gemini/antigravity/conversations/*.db`, prints each conversation's resolved
    /// links, and asserts one of them includes a path whose `candidate_key` contains
    /// `example\suba`. If no real conversation resolves to the ExampleProj project, an
    /// ad-hoc run skips but the required RealData lane fails explicitly. Ignored by
    /// default (machine-specific); run with
    /// `cargo test -p hangar-discovery -- --ignored real_exampleproj_conversation`.
    #[test]
    #[ignore = "depends on the local user's real Antigravity data"]
    fn real_exampleproj_conversation_links_registered_root() {
        let home = home_dir();
        require_real_data!(home.is_some(), "the home directory is unavailable");
        let home = home.expect("home checked by require_real_data");
        let convo_dir = home
            .join(".gemini")
            .join("antigravity")
            .join("conversations");
        let entries = fs::read_dir(&convo_dir);
        require_real_data!(
            entries.is_ok(),
            "the real Antigravity conversations directory is unavailable",
        );
        let entries = entries.expect("conversation directory checked by require_real_data");
        let map = antigravity_proto_map();

        let mut example_link: Option<(PathBuf, PathBuf)> = None; // (db, example\suba link)
        let mut any_link = false;
        for entry in entries.flatten() {
            let db = entry.path();
            if db.extension().and_then(|ext| ext.to_str()) != Some("db") {
                continue;
            }
            let links = antigravity_conversation_projects(&db, &map);
            if !links.is_empty() {
                any_link = true;
            }
            eprintln!(
                "{} -> {:?}",
                db.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                links
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
            );
            if example_link.is_none() {
                if let Some(hit) = links.iter().find(|p| {
                    candidate_key(p)
                        .replace('/', "\\")
                        .contains("example\\suba")
                }) {
                    example_link = Some((db.clone(), hit.clone()));
                }
            }
        }

        require_real_data!(
            example_link.is_some(),
            &format!(
                "no real Antigravity conversation links the ExampleProj root D:\\Example\\SubA (any conversation linked at all: {any_link})"
            ),
        );
        let (db, root) = example_link.expect("ExampleProj link checked by require_real_data");
        eprintln!(
            "ExampleProj link found: conversation {} links registered root {}",
            db.display(),
            root.display()
        );
    }

    /// Real-data smoke check (`--ignored --nocapture`): a project used in several AI
    /// apps must expose all of them in `apps` so the app FILTER finds it under each —
    /// the #2 "I only see two Claude projects" fix. Prints multi-app paths and asserts
    /// at least one multi-app project includes Claude.
    #[test]
    #[ignore = "depends on the local user's real app registries"]
    fn real_project_app_states_have_multi_app_membership() {
        let states = project_app_states();
        require_real_data!(
            !states.is_empty(),
            "the configured AI app registries produced no project state",
        );
        let multi: Vec<_> = states.iter().filter(|(_, s)| s.apps.len() > 1).collect();
        eprintln!("paths with >1 app: {} of {}", multi.len(), states.len());
        for (key, state) in multi.iter().take(12) {
            eprintln!("  {key} -> {:?} (primary {:?})", state.apps, state.app);
        }
        assert!(
            states
                .values()
                .any(|s| s.apps.len() > 1 && s.apps.iter().any(|a| a == "claude")),
            "expected at least one multi-app project that includes claude"
        );
        let home = home_dir().expect("home directory");
        if opencode_state_db_for_home(&home).is_file() {
            assert!(
                states
                    .values()
                    .any(|state| state.apps.iter().any(|app| app == "opencode")),
                "installed OpenCode store should attribute at least one project"
            );
        }
        if omp_sessions_dir_for_home(&home).is_dir() {
            assert!(
                states
                    .values()
                    .any(|state| state.apps.iter().any(|app| app == "omp")),
                "installed OMP store should attribute at least one project"
            );
        }
    }

    #[test]
    fn extract_session_cwd_reads_payload_and_toplevel() {
        // payload.cwd (Codex) is read; a cwd-less line in between is skipped.
        let codex = concat!(
            "{\"type\":\"other\",\"foo\":1}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"C:\\\\Work\\\\CodeHangar\"}}\n"
        );
        assert_eq!(
            extract_session_cwd(codex),
            Some(PathBuf::from("C:\\Work\\CodeHangar"))
        );

        // top-level cwd (Claude) is read.
        let claude = "{\"type\":\"user\",\"cwd\":\"D:\\\\Work\\\\Thing\"}\n";
        assert_eq!(
            extract_session_cwd(claude),
            Some(PathBuf::from("D:\\Work\\Thing"))
        );

        // No cwd anywhere -> None.
        assert_eq!(extract_session_cwd("{\"type\":\"user\"}\n"), None);

        // Tolerant fallback: a line whose JSON escapes were already collapsed (as
        // `read_text_prefix` does) still yields the cwd via the manual scan.
        let mangled = "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"C:\\Work\\CodeHangar\"}}";
        assert_eq!(
            extract_session_cwd(mangled),
            Some(PathBuf::from("C:\\Work\\CodeHangar"))
        );
    }

    #[test]
    fn claude_project_roots_reads_cwd_not_dirname() {
        let home = tempdir_projectlike();
        // A real project root the session was recorded in.
        let real = home.path().join("Real Project");
        fs::create_dir_all(&real).unwrap();
        // The Claude project dir name is hyphen-lossy and does NOT decode to `real`.
        let proj_dir = home
            .path()
            .join(".claude")
            .join("projects")
            .join("C--Some-Hyphen-Name");
        fs::create_dir_all(&proj_dir).unwrap();
        fs::write(
            proj_dir.join("s.jsonl"),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\"}}",
                real.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        let roots = claude_project_roots(home.path());
        assert_eq!(roots.len(), 1, "exactly the recorded cwd");
        assert_eq!(candidate_key(&roots[0]), candidate_key(&real));
    }

    #[test]
    fn missing_path_keys_normalize_separators_but_preserve_case() {
        let back = candidate_key(Path::new(r"C:\NoSuchDir\Mixed Project"));
        let fwd = candidate_key(Path::new("C:/NoSuchDir/Mixed Project"));
        assert_eq!(back, fwd, "forward-slash and backslash keys must match");
        assert_eq!(back, r"exact:C:\NoSuchDir\Mixed Project");

        let different_case = candidate_key(Path::new(r"C:\NoSuchDir\mixed project"));
        assert_ne!(back, different_case);
        assert!(same_path(
            Path::new(r"C:\NoSuchDir\Mixed Project"),
            Path::new("C:/NoSuchDir/Mixed Project")
        ));
        assert!(!same_path(
            Path::new(r"C:\NoSuchDir\Mixed Project"),
            Path::new(r"C:\NoSuchDir\mixed project")
        ));
        assert!(is_child_of(
            Path::new(r"C:\NoSuchDir\Mixed Project\child"),
            Path::new(r"C:\NoSuchDir\Mixed Project")
        ));
        assert!(!is_child_of(
            Path::new(r"C:\NoSuchDir\mixed project\child"),
            Path::new(r"C:\NoSuchDir\Mixed Project")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn existing_safe_case_aliases_compare_by_native_identity() {
        let temp = tempdir().unwrap();
        let project = temp.path().join("AliasProject");
        fs::create_dir(&project).unwrap();
        let alias = temp.path().join("aliasproject");
        assert!(
            alias.is_dir(),
            "ordinary NTFS temp folder should ignore case"
        );

        assert_eq!(
            direct_local_path_identity(&project),
            direct_local_path_identity(&alias)
        );
        assert_eq!(candidate_key(&project), candidate_key(&alias));
        assert!(same_path(&project, &alias));

        let child = project.join("nested");
        fs::create_dir(&child).unwrap();
        assert!(is_child_of(&child, &alias));
    }

    #[cfg(windows)]
    #[test]
    fn case_sensitive_ntfs_registered_foo_never_claims_linked_lowercase_foo() {
        let temp = tempdir().unwrap();
        let parent = temp.path().join("case-sensitive-projects");
        fs::create_dir(&parent).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }

        let upper = parent.join("Foo");
        let lower = parent.join("foo");
        fs::create_dir(&upper).unwrap();
        fs::create_dir(&lower).unwrap();
        let lower_child = lower.join("nested");
        fs::create_dir(&lower_child).unwrap();

        assert_ne!(candidate_key(&upper), candidate_key(&lower));
        assert!(!same_path(&upper, &lower));
        assert!(!is_child_of(&lower, &upper));
        assert!(!is_child_of(&lower_child, &upper));

        let roots = vec![RegisteredRoot {
            project_id: Some(7),
            path: upper.clone(),
        }];
        assert_eq!(registered_project_ids_for_path(&upper, &roots), vec![7]);
        assert!(registered_project_ids_for_path(&lower, &roots).is_empty());
        assert!(registered_project_ids_for_path(&lower_child, &roots).is_empty());

        let linked_lower = SessionBuilder {
            path: temp.path().join("linked-lower.json"),
            display_name: Some("Linked lowercase project".to_string()),
            source_kind: "claude_app_sessions".to_string(),
            source_label: "Claude desktop conversations".to_string(),
            session_kind: "Claude".to_string(),
            linked_project_paths: BTreeSet::from([lower]),
            confidence: "High".to_string(),
            modified_ms: Some(1),
            wrapped_claude_session_id: None,
        };
        let out = finalize_sessions(
            BTreeMap::from([("lower".to_string(), linked_lower)]),
            &roots,
        );
        assert_eq!(out.len(), 1);
        assert!(out[0].linked_registered_project_ids.is_empty());
        assert_eq!(out[0].association, "unregistered_project_reference");
    }

    #[cfg(windows)]
    #[test]
    fn wsl_home_sources_register_the_full_per_app_set() {
        // A synthetic distro home — no live distro, no filesystem access. The sources
        // are pure UNC path strings, so the exact per-app set is assertable directly.
        let mut sources = Vec::new();
        let home = PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\home\dev");
        push_wsl_home_sources(&mut sources, "Ubuntu-24.04", &home);

        let by_kind = |kind: &str| {
            sources
                .iter()
                .find(|s| s.kind == kind)
                .map(|s| s.path.clone())
        };

        // Claude: the projects transcript store reuses the exact `claude_code_projects`
        // kind (so WSL transcripts hit the same parser + uuid dedup) plus skills.
        assert_eq!(
            by_kind("claude_code_projects"),
            Some(PathBuf::from(
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\.claude\projects"
            ))
        );
        assert!(sources
            .iter()
            .any(|s| s.kind == "wsl_ubuntu_24_04_dev_claude_skills"));

        // Codex: rollout stores reuse the exact rollout kinds, plus index/state/skills.
        assert_eq!(
            by_kind("codex_sessions"),
            Some(PathBuf::from(
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\.codex\sessions"
            ))
        );
        assert_eq!(
            by_kind("codex_archived_sessions"),
            Some(PathBuf::from(
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\.codex\archived_sessions"
            ))
        );
        assert_eq!(
            by_kind("codex_index"),
            Some(PathBuf::from(
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\.codex\session_index.jsonl"
            ))
        );
        assert_eq!(
            by_kind("codex_state"),
            Some(PathBuf::from(
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\.codex\state_5.sqlite"
            ))
        );
        assert!(sources
            .iter()
            .any(|s| s.kind == "wsl_ubuntu_24_04_dev_codex_skills"));

        // OpenClaw is switched off (RETIRED_APPS): none of its home/state/sessions/
        // memory/skills sources is registered inside WSL either.
        for suffix in ["home", "state_sessions", "sessions", "memory", "skills"] {
            let kind = format!("wsl_ubuntu_24_04_dev_openclaw_{suffix}");
            assert!(is_retired_source_kind(&kind), "{kind}");
            assert!(!sources.iter().any(|s| s.kind == kind), "registered {kind}");
        }
        assert!(!sources.iter().any(|s| s.mode == SourceMode::OpenClawState));

        // Hermes stays registered too (the pre-existing WSL coverage is preserved).
        assert!(sources.iter().any(|s| s.kind.contains("hermes")));

        // Antigravity and Cursor are deliberately NOT registered in-distro.
        assert!(!sources.iter().any(|s| s.kind.contains("cursor")));
        assert!(!sources.iter().any(|s| s.kind.contains("antigravity")));

        // Every registered source points at the distro share, so the gate and the
        // read-only/immutable opens apply uniformly.
        assert!(sources.iter().all(|s| s
            .path
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with(r"\\wsl.localhost\ubuntu-24.04\")));
    }

    #[cfg(windows)]
    #[test]
    fn wsl_sources_from_registers_each_injected_distro() {
        // The `push_wsl_sources_from` seam takes an explicit (distro, home) list, so
        // multi-distro registration is verifiable without any live distro.
        let mut sources = Vec::new();
        push_wsl_sources_from(
            &mut sources,
            vec![
                (
                    "Ubuntu".to_string(),
                    PathBuf::from(r"\\wsl.localhost\Ubuntu\home\a"),
                ),
                (
                    "Debian".to_string(),
                    PathBuf::from(r"\\wsl.localhost\Debian\home\b"),
                ),
            ],
        );
        // Each distro contributes its own Claude projects source (same reused kind,
        // distinct share path) and a distinct per-home Hermes kind. OpenClaw is
        // switched off (RETIRED_APPS), so neither distro gets an OpenClaw source.
        let claude_sources = sources
            .iter()
            .filter(|s| s.kind == "claude_code_projects")
            .count();
        assert_eq!(claude_sources, 2);
        assert!(sources
            .iter()
            .any(|s| s.kind == "wsl_ubuntu_a_hermes_sessions"));
        assert!(sources
            .iter()
            .any(|s| s.kind == "wsl_debian_b_hermes_sessions"));
        assert!(!sources.iter().any(|s| s.kind.contains("openclaw")));
    }

    #[cfg(windows)]
    #[test]
    fn wsl_sources_absent_when_scan_gate_off() {
        // The gate defaults off; force it off explicitly and restore. This only ever
        // sets OFF (the default), so it can never race a parallel test into a
        // surprise ON.
        let previous = wsl_scan_enabled();
        set_wsl_scan_enabled(false);

        // With scanning off, the enumeration yields nothing without spawning wsl.exe
        // or statting any `\\wsl.localhost` share, so no WSL source is registered.
        assert!(wsl_distro_homes().is_empty());
        let mut sources = Vec::new();
        push_wsl_sources(&mut sources);
        assert!(
            !sources.iter().any(|s| {
                let p = s.path.to_string_lossy().to_ascii_lowercase();
                p.starts_with(r"\\wsl.localhost\") || p.starts_with(r"\\wsl$\")
            }),
            "no WSL sources may be registered while the scan gate is off"
        );

        set_wsl_scan_enabled(previous);
    }

    #[test]
    fn wsl_share_paths_are_never_canonicalized_while_the_gate_is_off() {
        // The gate is process-wide; force it off for this test and restore after
        // (it defaults off, so parallel tests never see a surprise flip to on).
        let previous = wsl_scan_enabled();
        set_wsl_scan_enabled(false);

        // Detection is purely textual: both share names, either separator style,
        // any case, and the verbatim-UNC form — but never a lookalike local path.
        assert!(is_wsl_unc_path(Path::new(
            r"\\wsl.localhost\Ubuntu\home\user\proj"
        )));
        assert!(is_wsl_unc_path(Path::new(r"\\wsl$\Ubuntu\home\user\proj")));
        assert!(is_wsl_unc_path(Path::new(r"\\WSL.LOCALHOST\Ubuntu\proj")));
        assert!(is_wsl_unc_path(Path::new("//wsl.localhost/Ubuntu/proj")));
        assert!(is_wsl_unc_path(Path::new(
            r"\\?\UNC\wsl.localhost\Ubuntu\proj"
        )));
        assert!(!is_wsl_unc_path(Path::new(r"C:\wsl.localhost\not-a-share")));
        assert!(!is_wsl_unc_path(Path::new(r"\\server\share\proj")));

        // With the gate off every filesystem probe of a WSL share is blocked, so
        // `canonical_or_original` must return the input untouched (a canonicalize
        // would stat the share and can cold-boot the distro at startup)…
        let share = Path::new(r"\\wsl.localhost\NoSuchDistro-CH-Test\home\user\proj");
        assert!(wsl_path_blocked_by_gate(share));
        assert_eq!(canonical_or_original(share), share.to_path_buf());
        // …while `candidate_key` normalizes separators but preserves spelling,
        // so missing/case-sensitive WSL paths cannot be merged without authority.
        assert_eq!(
            candidate_key(share),
            r"exact:\\wsl.localhost\NoSuchDistro-CH-Test\home\user\proj"
        );
        assert_eq!(
            candidate_key(Path::new(
                "//wsl.localhost/NoSuchDistro-CH-Test/home/user/proj"
            )),
            candidate_key(share)
        );
        assert_ne!(
            candidate_key(Path::new(
                r"\\wsl.localhost\nosuchdistro-ch-test\home\user\proj"
            )),
            candidate_key(share)
        );
        assert!(direct_local_path_identity(share).is_none());

        set_wsl_scan_enabled(previous);
    }

    #[cfg(windows)]
    #[test]
    fn broad_container_uses_generic_drive_depth_not_hardcoded_paths() {
        // Depth below the drive root: C:\ = 0, C:\X = 1, C:\X\Y = 2.
        assert_eq!(drive_root_depth(Path::new(r"C:\")), Some(0));
        assert_eq!(drive_root_depth(Path::new(r"C:\Tools")), Some(1));
        assert_eq!(drive_root_depth(Path::new(r"C:\Tools\Sub")), Some(2));
        assert_eq!(drive_root_depth(Path::new(r"C:\Tools\Sub\Proj")), Some(3));
        assert_eq!(drive_root_depth(Path::new(r"relative\path")), None);

        // A drive root and shallow folders with no project identity are broad
        // containers — derived generically from depth, with no machine-specific
        // folder list. Non-existent paths carry no identity, so the depth-1/2
        // branch resolves without touching disk content.
        assert!(is_broad_container_path(Path::new(r"C:\")));
        assert!(is_broad_container_path(Path::new(r"C:\NoSuchWorkspace")));
        assert!(is_broad_container_path(Path::new(
            r"C:\NoSuchWorkspace\NoSuchContainer"
        )));
        // Anything deeper than two levels is never swept up by this heuristic.
        assert!(!is_broad_container_path(Path::new(r"C:\A\B\C\RealProject")));
    }

    #[test]
    fn codex_session_project_roots_excludes_scratch() {
        let home = tempdir_projectlike();
        let day = home
            .path()
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("06")
            .join("14");
        fs::create_dir_all(&day).unwrap();

        // A real project root.
        let real = home.path().join("RealCodexProject");
        fs::create_dir_all(&real).unwrap();
        fs::write(
            day.join("rollout-real.jsonl"),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{}\"}}}}\n",
                real.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        // A per-conversation scratch dir (date-prefixed component) -> excluded.
        let scratch = home
            .path()
            .join("Documents")
            .join("Codex")
            .join("2026-06-14")
            .join("o-que-est-a-fazer-com");
        fs::create_dir_all(&scratch).unwrap();
        fs::write(
            day.join("rollout-scratch.jsonl"),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{}\"}}}}\n",
                scratch.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        let roots = codex_session_project_roots(home.path());
        assert_eq!(roots.len(), 1, "only the real project, scratch excluded");
        assert_eq!(candidate_key(&roots[0]), candidate_key(&real));
        assert!(!roots.iter().any(|path| is_agent_scratch_path(path)));
    }

    #[test]
    fn codex_session_links_only_cwd() {
        let home = tempdir_projectlike();
        // Parent = the session cwd; child = a subfolder also mentioned in the body.
        let parent = home.path().join("ParentProject");
        let child = parent.join("nested-module");
        fs::create_dir_all(&child).unwrap();

        let session = home.path().join("rollout-link.jsonl");
        fs::write(
            &session,
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{parent}\"}}}}\nthe agent then edited {child}\n",
                parent = parent.to_string_lossy().replace('\\', "\\\\"),
                child = child.to_string_lossy().replace('\\', "\\\\"),
            ),
        )
        .unwrap();

        let source = DiscoverySource {
            kind: "codex_sessions".to_string(),
            label: "Codex sessions".to_string(),
            path: session,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);

        assert!(
            candidates.contains_key(&candidate_key(&parent)),
            "the session cwd (parent) is a candidate"
        );
        assert!(
            !candidates.contains_key(&candidate_key(&child)),
            "a subfolder mentioned in the body must NOT become a separate project"
        );
        // The session is listed and linked to exactly the cwd.
        let finalized = finalize_sessions(sessions, &[]);
        assert_eq!(finalized.len(), 1);
        assert_eq!(finalized[0].linked_project_paths.len(), 1);
    }

    /// A Codex rollout as Codex writes it: the `session_meta` line (with `source`,
    /// an optional parent thread and `base_instructions` of `instructions_bytes`),
    /// then one user turn. `source` is raw JSON, e.g. `"vscode"` or `{"subagent":…}`.
    fn codex_rollout_body(
        id: &str,
        cwd: &Path,
        source: &str,
        parent: Option<&str>,
        instructions_bytes: usize,
    ) -> String {
        let parent = parent
            .map(|parent| format!("\"parent_thread_id\":\"{parent}\","))
            .unwrap_or_default();
        format!(
            "{{\"timestamp\":\"2026-09-25T10:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{{\"session_id\":\"{id}\",\"id\":\"{id}\",{parent}\"timestamp\":\"2026-09-25T10:00:00.000Z\",\"cwd\":\"{cwd}\",\"originator\":\"Codex Desktop\",\"cli_version\":\"0.130.0\",\"source\":{source},\"model_provider\":\"openai\",\"base_instructions\":{{\"text\":\"{instructions}\"}}}}}}\n\
             {{\"timestamp\":\"2026-09-25T10:00:01.000Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"Fix the build\"}}]}}}}\n",
            cwd = cwd.to_string_lossy().replace('\\', "\\\\"),
            instructions = "x".repeat(instructions_bytes),
        )
    }

    /// The 26 Sep count jump: Codex writes every sub-agent it spawns (workers,
    /// explorers, nested helpers, guardian reviews) to its own rollout next to the
    /// conversation that spawned it, and 853 of 1,163 rollouts on the real machine
    /// were such helpers. They belong to their parent conversation, so they must
    /// not be listed as conversations, while every genuine top-level rollout (live,
    /// archived, CLI, headless `exec`, and old rollouts without a `source`) still is.
    #[test]
    fn codex_subagent_rollouts_are_not_counted_as_conversations() {
        let home = tempdir_projectlike();
        let project = home.path().join("CodexParentProj");
        fs::create_dir_all(&project).unwrap();
        // A spawned worker that ran in a folder of its own: the folder still counts
        // as work done there, even though the worker is not a conversation.
        let worker_folder = home.path().join("CodexWorkerCheckout");
        fs::create_dir_all(&worker_folder).unwrap();
        let codex = home.path().join(".codex");
        let day = codex.join("sessions").join("2026").join("09").join("25");
        let archived = codex.join("archived_sessions");
        fs::create_dir_all(&day).unwrap();
        fs::create_dir_all(&archived).unwrap();
        let id = |n: u32| format!("019d0000-0000-7000-8000-{n:012}");
        let write = |dir: &Path, n: u32, body: String| {
            fs::write(
                dir.join(format!("rollout-2026-09-25T10-00-{n:02}-{}.jsonl", id(n))),
                body,
            )
            .unwrap();
        };
        let spawn = |parent: &str, depth: u32| {
            format!(
                "{{\"subagent\":{{\"thread_spawn\":{{\"parent_thread_id\":\"{parent}\",\"depth\":{depth},\"agent_path\":null,\"agent_nickname\":\"Ada\",\"agent_role\":\"worker\"}}}}}}"
            )
        };
        // Top-level conversations: all must be listed.
        write(
            &day,
            1,
            codex_rollout_body(&id(1), &project, "\"vscode\"", None, 16),
        );
        write(
            &day,
            2,
            codex_rollout_body(&id(2), &project, "\"cli\"", None, 16),
        );
        write(
            &day,
            3,
            codex_rollout_body(&id(3), &project, "\"exec\"", None, 16),
        );
        // An old rollout whose first line predates `session_meta`.
        write(
            &day,
            4,
            format!(
                "{{\"id\":\"{}\",\"timestamp\":\"2025-05-01T10:00:00.000Z\",\"instructions\":null}}\n",
                id(4)
            ),
        );
        write(
            &archived,
            5,
            codex_rollout_body(&id(5), &project, "\"vscode\"", None, 16),
        );
        // Sub-agents of conversation 1: none may be listed.
        let parent_id = id(1);
        let parent = Some(parent_id.as_str());
        let worker = id(11);
        let archived_parent = id(5);
        write(
            &day,
            11,
            codex_rollout_body(&worker, &worker_folder, &spawn(&parent_id, 1), parent, 16),
        );
        // A helper spawned by a helper (42 of the 101 real parents were helpers).
        write(
            &day,
            12,
            codex_rollout_body(&id(12), &project, &spawn(&worker, 2), Some(&worker), 16),
        );
        write(
            &day,
            13,
            codex_rollout_body(
                &id(13),
                &project,
                "{\"subagent\":{\"other\":\"guardian\"}}",
                parent,
                16,
            ),
        );
        write(
            &day,
            14,
            codex_rollout_body(&id(14), &project, "{\"subagent\":\"review\"}", parent, 16),
        );
        // Real `session_meta` lines run to 16-64 KB; this one is past a 64 KB prefix.
        write(
            &day,
            15,
            codex_rollout_body(&id(15), &project, &spawn(&parent_id, 1), parent, 100 * 1024),
        );
        write(
            &archived,
            16,
            codex_rollout_body(
                &id(16),
                &project,
                &spawn(&archived_parent, 1),
                Some(&archived_parent),
                16,
            ),
        );

        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        for (kind, path) in [
            ("codex_sessions", codex.join("sessions")),
            ("codex_archived_sessions", archived.clone()),
        ] {
            let source = DiscoverySource {
                kind: kind.to_string(),
                label: kind.to_string(),
                path,
                detail: None,
                mode: SourceMode::TextMetadata,
            };
            scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        }
        let listed = finalize_sessions(sessions, &[]);
        let listed_ids = listed
            .iter()
            .filter_map(|session| codex_rollout_session_id(Path::new(&session.path)))
            .collect::<BTreeSet<_>>();
        let expected = [1, 2, 3, 4, 5].map(id).into_iter().collect::<BTreeSet<_>>();
        assert_eq!(
            listed_ids, expected,
            "exactly the five top-level conversations are listed, no sub-agent"
        );
        assert_eq!(listed.len(), 5);
        assert!(
            candidates.contains_key(&candidate_key(&worker_folder)),
            "a folder only a sub-agent worked in still becomes a project candidate"
        );
        // Sub-agents in a folder already recorded add nothing: at most the first one
        // scanned (files go newest first) links it, never one link per sub-agent.
        let subagent_files = [11, 12, 13, 14, 15].map(|n| {
            display_path(&day.join(format!("rollout-2026-09-25T10-00-{n:02}-{}.jsonl", id(n))))
        });
        let project_links_from_subagents = candidates[&candidate_key(&project)]
            .signals
            .iter()
            .filter(|signal| signal.kind == "session_path")
            .filter(|signal| {
                signal
                    .detail
                    .as_ref()
                    .is_some_and(|detail| subagent_files.contains(detail))
            })
            .count();
        assert!(
            project_links_from_subagents <= 1,
            "sub-agents repeated the project link {project_links_from_subagents} times"
        );
    }

    #[test]
    fn codex_subagent_detection_reads_only_the_session_meta_source() {
        let dir = tempdir_projectlike();
        let file = dir.path().join("rollout.jsonl");
        let cwd = dir.path();
        let check = |body: &str| {
            fs::write(&file, body).unwrap();
            codex_rollout_head(&file).is_some_and(|head| head.subagent)
        };
        let meta = |source: &str| codex_rollout_body("x", cwd, source, None, 16);
        // The folder comes from the same parsed line, JSON escapes decoded.
        fs::write(&file, meta("{\"subagent\":\"review\"}")).unwrap();
        assert_eq!(
            codex_rollout_head(&file).and_then(|head| head.cwd),
            Some(cwd.to_path_buf())
        );
        assert!(check(&meta(
            "{\"subagent\":{\"thread_spawn\":{\"depth\":1}}}"
        )));
        assert!(check(&meta("{\"subagent\":\"compact\"}")));
        assert!(check(&format!(
            "\u{feff}{}",
            meta("{\"subagent\":\"review\"}")
        )));
        // One line and no trailing newline is still a whole first line.
        assert!(check(
            meta("{\"subagent\":\"review\"}").lines().next().unwrap()
        ));
        for top_level in [
            "\"vscode\"",
            "\"cli\"",
            "\"exec\"",
            "null",
            "{\"other\":\"x\"}",
        ] {
            assert!(!check(&meta(top_level)), "{top_level} is a conversation");
        }
        // Only the `session_meta` record decides; a later line cannot.
        assert!(!check(&format!(
            "{}{}",
            meta("\"vscode\""),
            meta("{\"subagent\":\"review\"}")
        )));
        assert!(!check(
            "{\"type\":\"response_item\",\"payload\":{\"source\":{\"subagent\":\"review\"}}}\n"
        ));
        // Unreadable, empty or cut heads never hide a file.
        assert!(!check(""));
        assert!(!check("not json\n"));
        assert!(!check(
            "{\"type\":\"session_meta\",\"payload\":{\"source\":{\"subagent\""
        ));
        fs::write(&file, "0123456789abcdef\nrest").unwrap();
        assert_eq!(
            read_first_line_verbatim(&file, 16).as_deref(),
            Some("0123456789abcdef")
        );
        assert_eq!(
            read_first_line_verbatim(&file, 15),
            None,
            "a cut line is not parsed"
        );
        assert!(codex_rollout_head(&dir.path().join("missing.jsonl")).is_none());
    }

    /// The one listing that skips marker checks finds every marker the full checks
    /// found: nested ones, names in another case, and none in an empty folder.
    #[test]
    fn folder_listing_skips_only_markers_that_are_not_there() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("ListedProj");
        fs::create_dir_all(project.join(".github")).unwrap();
        fs::create_dir_all(project.join(".cursor").join("rules")).unwrap();
        fs::write(project.join("Cargo.toml"), "[package]\n").unwrap();
        fs::write(project.join("readme.MD"), "# x\n").unwrap();
        fs::write(project.join(".github").join("copilot-instructions.md"), "x").unwrap();
        let names = folder_entry_names(&project).expect("a local folder is listed");
        assert!(may_hold(Some(&names), "Cargo.toml"));
        assert!(
            may_hold(Some(&names), "README.md"),
            "names in another case still match"
        );
        assert!(may_hold(Some(&names), ".github/copilot-instructions.md"));
        assert!(may_hold(Some(&names), ".cursor\\rules"));
        assert!(!may_hold(Some(&names), "package.json"));
        assert!(
            may_hold(None, "package.json"),
            "a folder that can't be listed checks every marker"
        );
        let kinds = project_markers_in_dir(&project)
            .iter()
            .map(|marker| marker.file_name)
            .collect::<Vec<_>>();
        assert!(kinds.contains(&"Cargo.toml"), "{kinds:?}");
        assert!(
            kinds.contains(&".github/copilot-instructions.md"),
            "{kinds:?}"
        );
        assert!(!kinds.contains(&"package.json"), "{kinds:?}");
        let empty = dir.path().join("EmptyProj");
        fs::create_dir_all(&empty).unwrap();
        assert!(project_markers_in_dir(&empty).is_empty());
        assert!(!has_project_identity(&empty));
    }

    /// The folder memo lives for one scan: outside a scan every check reads the disk,
    /// inside one the first answer stands, and the next scan sees what changed.
    #[test]
    fn folder_memo_lasts_one_scan_and_changes_no_result() {
        let dir = tempdir_projectlike();
        let project = dir.path().join("MemoProj");
        assert!(!discovery_metadata_directory_exists(&project));
        fs::create_dir_all(&project).unwrap();
        assert!(discovery_metadata_directory_exists(&project));
        assert!(!has_project_identity(&project));
        {
            let _scan = ScanFolderMemo::enter();
            assert!(!has_project_identity(&project));
            fs::write(project.join("README.md"), "# Memo").unwrap();
            assert!(
                !has_project_identity(&project) && project_markers_in_dir(&project).is_empty(),
                "one scan keeps one answer per folder"
            );
            {
                let _nested = ScanFolderMemo::enter();
                assert!(has_project_identity(&project), "a new scan starts empty");
            }
            assert!(
                !has_project_identity(&project),
                "the outer scan's memo is back"
            );
        }
        assert!(has_project_identity(&project), "no memo outside a scan");
        let scan = ScanFolderMemo::enter();
        assert_eq!(project_markers_in_dir(&project).len(), 1);
        drop(scan);

        // The same fixture scanned with and without the memo gives the same result.
        let codex = dir.path().join(".codex").join("sessions");
        fs::create_dir_all(&codex).unwrap();
        for n in 0..4_u32 {
            let id = format!("019d0000-0000-7000-8000-{n:012}");
            fs::write(
                codex.join(format!("rollout-2026-09-25T10-00-0{n}-{id}.jsonl")),
                codex_rollout_body(&id, &project, "\"vscode\"", None, 16),
            )
            .unwrap();
        }
        let source = DiscoverySource {
            kind: "codex_sessions".to_string(),
            label: "codex_sessions".to_string(),
            path: codex,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let run = |memo: bool| {
            let _scan = memo.then(ScanFolderMemo::enter);
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            scan_text_metadata_source(&source, &mut candidates, &mut sessions);
            let candidates = candidates
                .into_values()
                .map(|builder| {
                    (
                        candidate_key(&builder.path),
                        builder.score,
                        builder.signals.len(),
                    )
                })
                .collect::<Vec<_>>();
            let sessions = finalize_sessions(sessions, &[])
                .into_iter()
                .map(|session| (session.path, session.linked_project_paths))
                .collect::<Vec<_>>();
            (candidates, sessions)
        };
        let without = run(false);
        assert_eq!(without.1.len(), 4);
        assert_eq!(run(true), without);
    }

    /// The folders the scan memo holds now, and about how many bytes they take (each
    /// key's text, its facts and marker list, and a hash table slot).
    fn scan_folder_memo_contents() -> (Vec<String>, usize) {
        SCAN_FOLDER_MEMO.with(|memo| {
            let memo = memo.borrow();
            let Some(facts) = memo.as_ref() else {
                return (Vec::new(), 0);
            };
            let slots = facts.capacity()
                * (std::mem::size_of::<String>() + std::mem::size_of::<FolderFacts>() + 1);
            let owned = facts
                .iter()
                .map(|(key, fact)| {
                    key.capacity()
                        + fact.markers.as_ref().map_or(0, |markers| {
                            markers.capacity() * std::mem::size_of::<ProjectMarker>()
                        })
                })
                .sum::<usize>();
            (facts.keys().cloned().collect(), slots + owned)
        })
    }

    /// A walk proves only what its folder listing calls a folder, never a file, and a
    /// folder search's walk leaves the scan memo alone: it reaches each folder once,
    /// and remembering every entry of a ~1.15M-entry search took ~250-350 MB.
    #[test]
    fn folder_walks_prove_only_folders_and_leave_the_scan_memo_alone() {
        let dir = tempdir_projectlike();
        let root = dir.path().join("walk");
        for folder in ["a", "b", "a/deeper"] {
            let path = root.join(folder);
            fs::create_dir_all(&path).unwrap();
            for n in 0..5 {
                fs::write(path.join(format!("file-{n}.json")), "{}").unwrap();
            }
        }
        let source = DiscoverySource {
            kind: "deep_scan_root".to_string(),
            label: "Folder you searched".to_string(),
            path: root.clone(),
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let _scan = ScanFolderMemo::enter();
        let mut candidates = BTreeMap::new();
        let limits = FolderScanLimits {
            max_depth: DEEP_ROOT_DEPTH,
            max_dirs: DEEP_ROOT_MAX_DIRS,
            max_duration: None,
        };
        assert_eq!(
            scan_folder_source(
                &source,
                &mut candidates,
                limits,
                "deep_folder_marker",
                4,
                true
            ),
            None
        );
        let remembered = scan_folder_memo_contents().0;
        assert!(remembered.is_empty(), "the walk remembered {remembered:?}");
        // The scan's memo is back after the walk, for the checks that repeat.
        assert!(discovery_metadata_directory_exists(&root));
        assert_eq!(scan_folder_memo_contents().0.len(), 1);

        // A text store's walk may remember its folders, never its files.
        let files = bounded_metadata_files(&root, SOURCE_SCAN_DEPTH, 100);
        assert_eq!(files.len(), 15);
        let remembered = scan_folder_memo_contents().0;
        assert!(
            remembered.iter().all(|key| !key.ends_with(".json")),
            "{remembered:?}"
        );
        assert_eq!(
            remembered.len(),
            4,
            "the store and its three folders: {remembered:?}"
        );
    }

    /// A walk checks a folder again right before it lists it, never from the scan
    /// memo: the memo can hold a "yes" from long before, and a folder swapped for a
    /// link or junction since then must not be listed (its target could be anywhere).
    #[cfg(windows)]
    #[test]
    fn walks_never_list_a_folder_swapped_for_a_link_after_it_was_checked() {
        let dir = tempdir().unwrap();
        let store = dir.path().join("store");
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(&store).unwrap();
        fs::create_dir_all(elsewhere.join("inner")).unwrap();
        fs::write(elsewhere.join("notes.json"), "{}").unwrap();
        let _scan = ScanFolderMemo::enter();
        assert!(discovery_metadata_directory_exists(&store));
        fs::remove_dir(&store).unwrap();
        create_test_directory_link(&elsewhere, &store).unwrap();
        // The memo still says "a folder"; the check before listing looks again.
        assert!(discovery_metadata_directory_exists(&store));
        assert!(!discovery_directory_listable_now(&store));

        assert!(bounded_metadata_files(&store, SOURCE_SCAN_DEPTH, 100).is_empty());
        let reached = scan_folder_memo_contents()
            .0
            .into_iter()
            .filter(|key| key.ends_with("inner"))
            .collect::<Vec<_>>();
        assert!(
            reached.is_empty(),
            "the link's target was listed: {reached:?}"
        );
        assert_eq!(estimate_dir(&store), (Some(0), Some(0), true));
    }

    /// Explicit local measurement (`--ignored --nocapture`): a folder search over a
    /// synthetic tree of 200,000 files in 400 folders, walked with the scan memo
    /// installed the way a folder search installs it. Prints the walk's time and
    /// what the memo holds after it.
    #[test]
    #[ignore = "creates 200,000 files; prints timings and memo size"]
    fn synthetic_folder_search_memo_and_time() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("tree");
        let created = Instant::now();
        for folder in 0..400 {
            let path = root.join(format!("folder-{folder:03}"));
            fs::create_dir_all(&path).unwrap();
            for n in 0..500 {
                fs::write(path.join(format!("file-{n:03}.txt")), "x").unwrap();
            }
        }
        eprintln!(
            "created 200000 files in {} ms",
            created.elapsed().as_millis()
        );
        let source = DiscoverySource {
            kind: "deep_scan_root".to_string(),
            label: "Folder you searched".to_string(),
            path: root,
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let _scan = ScanFolderMemo::enter();
        let started = Instant::now();
        let mut candidates = BTreeMap::new();
        let cut_off = scan_folder_source(
            &source,
            &mut candidates,
            FolderScanLimits {
                max_depth: DEEP_ROOT_DEPTH,
                max_dirs: DEEP_ROOT_MAX_DIRS,
                max_duration: None,
            },
            "deep_folder_marker",
            4,
            true,
        );
        let walk_ms = started.elapsed().as_millis();
        let (keys, bytes) = scan_folder_memo_contents();
        eprintln!(
            "walk_ms={walk_ms} cut_off={cut_off:?} memo_entries={} memo_bytes~={bytes}",
            keys.len()
        );
    }

    /// Every cut-off of a text store is reported, and says whether a conversation
    /// could be missing: never for Claude once all its transcripts were read (the cap
    /// stopped among the files inside conversation folders, as on the real machine),
    /// always when the cap came first, and never for a store that lists none.
    #[test]
    fn text_store_cut_offs_say_whether_conversations_may_be_missing() {
        let home = tempdir_projectlike();
        let project = home.path().join("CapProj");
        fs::create_dir_all(&project).unwrap();
        let line = format!(
            "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":\"Plan it\"}}}}\n",
            project.to_string_lossy().replace('\\', "\\\\")
        );
        let claude = home.path().join(".claude").join("projects");
        let folder = claude.join("C--CapProj");
        let ids = [
            "1a1a1a1a-0000-4000-8000-00000000001a",
            "2b2b2b2b-0000-4000-8000-00000000002b",
        ];
        fs::create_dir_all(&folder).unwrap();
        for id in ids {
            fs::write(folder.join(format!("{id}.jsonl")), &line).unwrap();
            let helpers = folder.join(id).join("subagents");
            fs::create_dir_all(&helpers).unwrap();
            for n in 0..3 {
                fs::write(helpers.join(format!("agent-{n}.jsonl")), &line).unwrap();
            }
        }
        let source = |kind: &str, path: PathBuf| DiscoverySource {
            kind: kind.to_string(),
            label: kind.to_string(),
            path,
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let scan = |source: &DiscoverySource, budget: Duration, max_files: usize| {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let cut_off = scan_text_metadata_source_with_limits(
                source,
                &mut candidates,
                &mut sessions,
                budget,
                max_files,
            );
            (cut_off, finalize_sessions(sessions, &[]).len())
        };
        let claude_source = source("claude_code_projects", claude.clone());
        let enough = Duration::from_secs(30);
        // 8 files. The cap stops among the helpers: both conversations are listed,
        // and what is left is their own sub-agent runs, so it is not a cut-off.
        assert_eq!(scan(&claude_source, enough, 4), (None, 2));
        // The cap stops before the second transcript: it may be missing.
        assert_eq!(
            scan(&claude_source, enough, 1),
            (Some(CutOff::size(true)), 1)
        );
        assert_eq!(scan(&claude_source, enough, 100), (None, 2));
        // Out of time before a transcript was read.
        assert_eq!(
            scan(&claude_source, Duration::ZERO, 100).0,
            Some(CutOff::time(true))
        );
        // A store that lists no conversation can only miss project folders.
        let brain = home.path().join("brain");
        fs::create_dir_all(&brain).unwrap();
        for n in 0..3 {
            fs::write(brain.join(format!("task-{n}.md")), "notes").unwrap();
        }
        let brain_source = source("gemini_antigravity_brain", brain.clone());
        assert_eq!(scan(&brain_source, enough, 2).0, Some(CutOff::size(false)));
        // Every conversation's notes read, only its internal files left: no cut-off.
        let noted = brain.join("1c1c1c1c-0000-4000-8000-00000000001c");
        let internal = noted.join(".system_generated").join("messages");
        fs::create_dir_all(&internal).unwrap();
        fs::write(noted.join("walkthrough.md"), "notes").unwrap();
        for n in 0..3 {
            fs::write(internal.join(format!("m-{n}.json")), "{}").unwrap();
        }
        let flat_and_noted = scan(&brain_source, enough, 5).0;
        assert_eq!(
            flat_and_noted, None,
            "cap reached among internal files only"
        );
        assert_eq!(
            scan(&brain_source, Duration::ZERO, 100).0,
            Some(CutOff::time(false))
        );
        // A store holding exactly as many files as one scan reads was read completely, so it is
        // not "too big to read fully" and no "+" belongs on its count.
        let exact = home.path().join("exact");
        fs::create_dir_all(&exact).unwrap();
        for n in 0..5 {
            fs::write(exact.join(format!("task-{n}.md")), "notes").unwrap();
        }
        let exact_source = source("gemini_antigravity_brain", exact.clone());
        assert_eq!(scan(&exact_source, enough, 5), (None, 0));
        // One more file than one scan reads is a real cut-off.
        fs::write(exact.join("task-5.md"), "notes").unwrap();
        assert_eq!(scan(&exact_source, enough, 5).0, Some(CutOff::size(false)));
    }

    #[test]
    fn database_and_folder_cut_offs_are_reported() {
        // Hermes lists its newest 5,000 conversations: reaching that limit means
        // older ones may exist.
        let dir = tempdir().unwrap();
        let hermes_home = dir.path().join(".hermes");
        fs::create_dir_all(&hermes_home).unwrap();
        let db_path = hermes_home.join("state.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
               id TEXT PRIMARY KEY, source TEXT NOT NULL, title TEXT, cwd TEXT,
               started_at REAL NOT NULL, ended_at REAL
             );",
        )
        .unwrap();
        let insert = |conn: &mut Connection, from: usize, to: usize| {
            let tx = conn.transaction().unwrap();
            for n in from..to {
                tx.execute(
                    "INSERT INTO sessions(id, source, title, started_at) VALUES (?1, 'cli', 'Chat', ?2)",
                    rusqlite::params![format!("hermes-{n:05}"), n as f64],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        };
        let mut conn = conn;
        insert(&mut conn, 0, HERMES_STATE_SESSION_LIMIT - 1);
        let source = DiscoverySource {
            kind: "hermes_state_sessions".to_string(),
            label: "Hermes conversation database".to_string(),
            path: db_path.clone(),
            detail: None,
            mode: SourceMode::HermesState,
        };
        let hermes = |source: &DiscoverySource| {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let cut_off = scan_hermes_state_source(source, &mut candidates, &mut sessions);
            (cut_off, sessions.len())
        };
        assert_eq!(hermes(&source), (None, HERMES_STATE_SESSION_LIMIT - 1));
        insert(
            &mut conn,
            HERMES_STATE_SESSION_LIMIT - 1,
            HERMES_STATE_SESSION_LIMIT + 1,
        );
        drop(conn);
        assert_eq!(
            hermes(&source),
            (Some(CutOff::size(true)), HERMES_STATE_SESSION_LIMIT)
        );
        // The report built for the sidebar marks it. Its conversations count as
        // possibly missing only when the report lists agent chats: by default it
        // leaves them out, and a "+" for chats that aren't shown would be false.
        let sidebar_report = |include_agents: bool| {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            scan_inventory_sources(
                vec![source.clone()],
                &DiscoveryOptions {
                    include_agents,
                    ..DiscoveryOptions::default()
                },
                true,
                &mut candidates,
                &mut sessions,
            )
            .into_iter()
            .map(|hit| {
                (
                    (
                        hit.scan_limited,
                        hit.conversations_may_be_missing,
                        hit.ran_out_of_time,
                    ),
                    hit.detail.unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>()
        };
        let with_agents = sidebar_report(true);
        assert_eq!(with_agents.len(), 1);
        assert_eq!(with_agents[0].0, (true, true, false));
        assert!(with_agents[0]
            .1
            .ends_with("some of its conversations may be missing from the list."));
        let without_agents = sidebar_report(false);
        assert_eq!(without_agents.len(), 1);
        assert_eq!(without_agents[0].0, (true, false, false));
        assert_eq!(
            without_agents[0].1,
            "This holds more than Code Hangar reads in one go, so some project folders its conversations point to may be missing. Its conversations are agent chats, which aren't listed unless you include them."
        );

        // Cursor's per-project transcripts stop at their time budget.
        let cursor = dir.path().join(".cursor").join("projects");
        let session_dir = cursor
            .join("c-Work-App")
            .join("agent-transcripts")
            .join("3c3c3c3c-0000-4000-8000-00000000003c");
        fs::create_dir_all(&session_dir).unwrap();
        fs::write(
            session_dir.join("3c3c3c3c-0000-4000-8000-00000000003c.jsonl"),
            "{}\n",
        )
        .unwrap();
        let cursor_source = DiscoverySource {
            kind: "cursor_project_transcripts".to_string(),
            label: "Cursor project conversations".to_string(),
            path: cursor,
            detail: None,
            mode: SourceMode::CursorProjectTranscripts,
        };
        let cursor_scan = |budget: Duration| {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let cut_off = scan_cursor_project_transcripts_source_with_budget(
                &cursor_source,
                &mut candidates,
                &mut sessions,
                budget,
            );
            (cut_off, sessions.len())
        };
        assert_eq!(cursor_scan(Duration::ZERO), (Some(CutOff::time(true)), 0));
        assert_eq!(cursor_scan(Duration::from_secs(30)), (None, 1));

        // A folder search that stops at its folder limit with folders still waiting.
        let tree = dir.path().join("tree");
        for name in ["a", "b", "c"] {
            fs::create_dir_all(tree.join(name)).unwrap();
        }
        let folder = DiscoverySource {
            kind: "test_known".to_string(),
            label: "Test folder".to_string(),
            path: tree,
            detail: None,
            mode: SourceMode::KnownFolder,
        };
        let limits = |max_dirs| FolderScanLimits {
            max_depth: 4,
            max_dirs,
            max_duration: None,
        };
        let mut candidates = BTreeMap::new();
        assert_eq!(
            scan_folder_source(
                &folder,
                &mut candidates,
                limits(2),
                "folder_marker",
                0,
                false
            ),
            Some(CutOff::size(false))
        );
        assert_eq!(
            scan_folder_source(
                &folder,
                &mut candidates,
                limits(10),
                "folder_marker",
                0,
                false
            ),
            None
        );
    }

    /// A cut-off never looks complete: the source is marked and says in plain words
    /// what may be missing and what to do.
    #[test]
    fn cut_off_sources_are_marked_with_plain_words() {
        let source = |kind: &str, mode: SourceMode| DiscoverySource {
            kind: kind.to_string(),
            label: "ChatGPT conversations".to_string(),
            path: PathBuf::from(r"C:\x"),
            detail: Some("Looks in ChatGPT conversations.".to_string()),
            mode,
        };
        let mark_with =
            |source: &DiscoverySource, cut_off: Option<CutOff>, include_agents: bool| {
                let mut hit = DiscoverySourceHit {
                    scan_limited: false,
                    conversations_may_be_missing: false,
                    ran_out_of_time: false,
                    source_kind: source.kind.clone(),
                    source_label: source.label.clone(),
                    path: display_path(&source.path),
                    exists: true,
                    detail: source.detail.clone(),
                };
                let options = DiscoveryOptions {
                    include_agents,
                    ..DiscoveryOptions::default()
                };
                record_cut_off(&mut hit, source, cut_off, &options);
                hit
            };
        let mark =
            |source: &DiscoverySource, cut_off: Option<CutOff>| mark_with(source, cut_off, false);
        let flags = |hit: &DiscoverySourceHit| {
            (
                hit.scan_limited,
                hit.conversations_may_be_missing,
                hit.ran_out_of_time,
            )
        };
        let codex = source("codex_sessions", SourceMode::TextMetadata);
        let untouched = mark(&codex, None);
        assert_eq!(flags(&untouched), (false, false, false));
        assert_eq!(untouched.detail, codex.detail);

        let hit = mark(&codex, Some(CutOff::time(true)));
        assert_eq!(flags(&hit), (true, true, true));
        assert_eq!(
            hit.detail.as_deref(),
            Some("Code Hangar ran out of time reading this, so some of its conversations may be missing from the list. Try again when your PC is less busy.")
        );
        let hit = mark(&codex, Some(CutOff::size(true)));
        assert_eq!(flags(&hit), (true, true, false));
        assert_eq!(
            hit.detail.as_deref(),
            Some("This holds more than Code Hangar reads in one go, so some of its conversations may be missing from the list.")
        );
        let claude = source("claude_code_projects", SourceMode::TextMetadata);
        let hit = mark(&claude, Some(CutOff::size(false)));
        assert_eq!(
            flags(&hit),
            (true, false, false),
            "every conversation was read; only project folders may be missing"
        );
        assert_eq!(
            flags(&mark(&claude, Some(CutOff::time(false)))),
            (true, false, true)
        );
        assert!(hit
            .detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with("Every conversation here was read")));
        let brain = source("gemini_antigravity_brain", SourceMode::TextMetadata);
        assert!(mark(&brain, Some(CutOff::size(false)))
            .detail
            .as_deref()
            .is_some_and(
                |detail| detail.ends_with("some project folders it points to may be missing.")
            ));
        let folder = source("deep_scan_root", SourceMode::KnownFolder);
        assert!(mark(&folder, Some(CutOff::size(false)))
            .detail
            .as_deref()
            .is_some_and(|detail| detail.ends_with("some projects in it may be missing.")));

        // Agent chats are left out of a report unless it includes them. A store of
        // them cut short then leaves no listed conversation out, and says only what
        // can be missing: project folders.
        let openclaw = source("openclaw_state_sessions", SourceMode::OpenClawState);
        let hidden = mark(&openclaw, Some(CutOff::time(true)));
        assert_eq!(flags(&hidden), (true, false, true));
        assert_eq!(
            hidden.detail.as_deref(),
            Some("Code Hangar ran out of time reading this, so some project folders its conversations point to may be missing. Try again when your PC is less busy. Its conversations are agent chats, which aren't listed unless you include them.")
        );
        let listed = mark_with(&openclaw, Some(CutOff::time(true)), true);
        assert_eq!(flags(&listed), (true, true, true));
        assert_eq!(listed.detail, mark(&codex, Some(CutOff::time(true))).detail);
        // Hiding agent chats changes nothing for the other apps' stores.
        assert_eq!(
            flags(&mark_with(&codex, Some(CutOff::size(true)), true)),
            flags(&mark(&codex, Some(CutOff::size(true))))
        );
    }

    /// A Hermes or OpenClaw home folder is read as a text store, and the
    /// `sessions.json` index in it is listed. So a cut-off there can leave
    /// conversations out: it never says every conversation was read unless the
    /// index was.
    #[test]
    fn agent_home_cut_offs_count_their_session_index() {
        let home = tempdir_projectlike();
        let project = home.path().join("AgentProj");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Agent").unwrap();
        let cwd = project.to_string_lossy().replace('\\', "\\\\");
        let hermes = home.path().join(".hermes");
        let openclaw = home.path().join(".openclaw");
        fs::create_dir_all(hermes.join("sessions")).unwrap();
        fs::create_dir_all(openclaw.join("agents").join("main").join("sessions")).unwrap();
        fs::write(
            hermes.join("sessions").join("sessions.json"),
            format!("{{\"chat-1\":{{\"session_id\":\"chat-1\",\"cwd\":\"{cwd}\"}}}}"),
        )
        .unwrap();
        fs::write(
            openclaw
                .join("agents")
                .join("main")
                .join("sessions")
                .join("sessions.json"),
            format!("{{\"agent:main:1\":{{\"sessionId\":\"s-1\",\"cwd\":\"{cwd}\"}}}}"),
        )
        .unwrap();
        // A file nearer the top, which the walk collects first.
        fs::write(hermes.join("notes.md"), "notes").unwrap();
        fs::write(openclaw.join("notes.md"), "notes").unwrap();
        let text_source = |kind: &str, path: &Path| DiscoverySource {
            kind: kind.to_string(),
            label: kind.to_string(),
            path: path.to_path_buf(),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let scan = |source: &DiscoverySource, budget: Duration, max_files: usize| {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let cut_off = scan_text_metadata_source_with_limits(
                source,
                &mut candidates,
                &mut sessions,
                budget,
                max_files,
            );
            (cut_off, finalize_sessions(sessions, &[]).len())
        };
        let enough = Duration::from_secs(30);
        for (kind, path) in [("hermes_home", &hermes), ("openclaw_home", &openclaw)] {
            let source = text_source(kind, path);
            assert!(source_can_list_conversations(&source), "{kind}");
            // Read to the end, the index lists its conversation.
            assert_eq!(scan(&source, enough, 100), (None, 1), "{kind}");
            // Out of time with the index unread.
            assert_eq!(
                scan(&source, Duration::ZERO, 100).0,
                Some(CutOff::time(true)),
                "{kind}"
            );
            // Stopped at the file cap before the index was collected.
            assert_eq!(
                scan(&source, enough, 1),
                (Some(CutOff::size(true)), 0),
                "{kind}"
            );
        }
        // NemoClaw's home lists nothing, so its cut-offs still can't miss one.
        let nemoclaw = text_source("nemoclaw_home", &hermes);
        assert!(!source_can_list_conversations(&nemoclaw));
        assert_eq!(scan(&nemoclaw, enough, 1).0, Some(CutOff::size(false)));
    }

    /// The Claude desktop app keeps its own file for each conversation
    /// (`claude-code-sessions/…/local_<id>.json`) and runs it as a Claude Code session
    /// whose transcript is `~/.claude/projects/<project>/<cliSessionId>.jsonl`: one
    /// conversation, two files. On the real machine 49 desktop rows duplicated a listed
    /// transcript. The transcript row stays (it holds the conversation) and shows the
    /// desktop app's title; a desktop file whose transcript is not listed stays too.
    #[test]
    fn claude_desktop_session_and_its_transcript_are_one_conversation() {
        let home = tempdir_projectlike();
        let project = home.path().join("DeskProj");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "# Desk").unwrap();
        let project_json = project.to_string_lossy().replace('\\', "\\\\");
        let transcripts = home.path().join(".claude").join("projects");
        let id_a = "0a0a0a0a-0000-4000-8000-00000000000a";
        let id_b = "0b0b0b0b-0000-4000-8000-00000000000b";
        let id_c = "0c0c0c0c-0000-4000-8000-00000000000c";
        let id_missing = "0d0d0d0d-0000-4000-8000-00000000000d";
        let transcript = |folder: &str, id: &str, cwd: &str, first_message: &str| {
            let dir = transcripts.join(folder);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{id}.jsonl"));
            fs::write(
                &path,
                format!(
                    "{{\"type\":\"user\",\"cwd\":\"{cwd}\",\"sessionId\":\"{id}\",\"isSidechain\":false,\"message\":{{\"role\":\"user\",\"content\":\"{first_message}\"}}}}\n"
                ),
            )
            .unwrap();
            path
        };
        let transcript_a = transcript(
            "C--DeskProj",
            id_a,
            &project_json,
            "Fix the flaky login test",
        );
        let transcript_b = transcript("C--DeskProj", id_b, &project_json, "CLI only conversation");
        // Recorded in a folder that no longer exists: the transcript is not listed.
        let gone = home
            .path()
            .join("DeletedFolder")
            .to_string_lossy()
            .replace('\\', "\\\\");
        let transcript_c = transcript(
            "C--DeletedFolder",
            id_c,
            &gone,
            "Chat from a removed folder",
        );

        let desktop = home
            .path()
            .join("Claude")
            .join("claude-code-sessions")
            .join("account")
            .join("org");
        fs::create_dir_all(&desktop).unwrap();
        let desktop_file = |n: u32, cli: Option<&str>, title: Option<&str>, cwd: &str| {
            let path = desktop.join(format!("local_{n:08}-0000-4000-8000-000000000000.json"));
            let cli = cli
                .map(|id| format!("\"cliSessionId\":\"{id}\","))
                .unwrap_or_default();
            let title = title
                .map(|title| format!("\"title\":\"{title}\","))
                .unwrap_or_default();
            // Real desktop files are one JSON line of up to ~207 KB, far past the
            // 64 KB prefix the path scan reads, with `cliSessionId` near the start.
            fs::write(
                &path,
                format!(
                    "{{\"sessionId\":\"local_{n}\",{cli}\"cwd\":\"{cwd}\",{title}\"remoteMcpServersConfig\":{{\"blob\":\"{}\"}}}}",
                    "y".repeat(100 * 1024)
                ),
            )
            .unwrap();
            path
        };
        let desktop_a = desktop_file(
            1,
            Some(id_a),
            Some("Desktop title for the login fix"),
            &project_json,
        );
        let desktop_a_again = desktop_file(2, Some(id_a), None, &project_json);
        let desktop_no_id = desktop_file(3, None, Some("Draft that never started"), &project_json);
        let desktop_missing = desktop_file(
            4,
            Some(id_missing),
            Some("Transcript was removed"),
            &project_json,
        );
        let desktop_unlisted =
            desktop_file(5, Some(id_c), Some("Chat from a removed folder"), &gone);

        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        for (kind, path) in [
            ("claude_code_projects", transcripts.clone()),
            (
                "claude_app_sessions",
                home.path().join("Claude").join("claude-code-sessions"),
            ),
        ] {
            let source = DiscoverySource {
                kind: kind.to_string(),
                label: kind.to_string(),
                path,
                detail: None,
                mode: SourceMode::TextMetadata,
            };
            scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        }
        let listed = finalize_sessions(sessions, &[]);
        let row = |path: &Path| {
            listed
                .iter()
                .find(|session| session.path == display_path(path))
        };

        let merged = row(&transcript_a).expect("the transcript row holds the conversation");
        assert_eq!(merged.display_name, "Desktop title for the login fix");
        assert!(
            merged
                .linked_project_paths
                .iter()
                .any(|path| candidate_key(Path::new(path)) == candidate_key(&project)),
            "the merged row keeps its project"
        );
        assert!(
            row(&desktop_a).is_none(),
            "the desktop copy folds into the transcript"
        );
        assert!(
            row(&desktop_a_again).is_none(),
            "so does a second desktop file"
        );
        assert_eq!(
            row(&transcript_b).map(|session| session.display_name.as_str()),
            Some("CLI only conversation")
        );
        assert!(
            row(&desktop_no_id).is_some(),
            "no session id: nothing to fold into"
        );
        assert!(
            row(&desktop_missing).is_some(),
            "its transcript is gone: it stays"
        );
        assert!(
            row(&transcript_c).is_none(),
            "fixture: this transcript is not listed"
        );
        assert!(
            row(&desktop_unlisted).is_some(),
            "a desktop file whose transcript is not listed stays, so the chat never vanishes"
        );
        assert_eq!(listed.len(), 5);
    }

    /// Claude Code keeps everything that belongs to one conversation in a folder named
    /// after it: sub-agent and workflow transcripts, workflow journals and run state,
    /// saved tool output. Its `memory/` folder holds notes. On the real machine a saved
    /// tool output and a memory note both carried a `"cwd"` line, so only the walk's
    /// file cap kept them off the list. A conversation is exactly `projects/<p>/<id>.jsonl`.
    #[test]
    fn claude_code_projects_lists_only_top_level_transcripts() {
        let home = tempdir_projectlike();
        let project = home.path().join("NestedProj");
        fs::create_dir_all(&project).unwrap();
        let cwd = project.to_string_lossy().replace('\\', "\\\\");
        let line = format!("{{\"type\":\"user\",\"cwd\":\"{cwd}\",\"message\":{{\"role\":\"user\",\"content\":\"Plan the release\"}}}}\n");
        let folder = home
            .path()
            .join(".claude")
            .join("projects")
            .join("C--NestedProj");
        let first = "1a1a1a1a-0000-4000-8000-00000000001a";
        let second = "2b2b2b2b-0000-4000-8000-00000000002b";
        let session_dir = folder.join(first);
        let nested = [
            session_dir.join("subagents").join("agent-a1b2c3.jsonl"),
            session_dir
                .join("subagents")
                .join("workflows")
                .join("wf_1a2b3c4d-5e6")
                .join("agent-d4e5f6.jsonl"),
            session_dir
                .join("subagents")
                .join("workflows")
                .join("wf_1a2b3c4d-5e6")
                .join("journal.jsonl"),
            session_dir.join("workflows").join("wf_1a2b3c4d-5e6.json"),
            session_dir.join("tool-results").join("toolu_01abc.txt"),
            folder.join("memory").join("notes.md"),
        ];
        for path in &nested {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("C:\\somewhere\\file.jsonl:1:{line}{line}")).unwrap();
        }
        for id in [first, second] {
            fs::write(folder.join(format!("{id}.jsonl")), &line).unwrap();
        }
        for path in &nested {
            assert!(
                !should_list_session_file(path, "claude_code_projects"),
                "{} is part of a conversation, not one",
                path.display()
            );
        }

        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: home.path().join(".claude").join("projects"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let listed = finalize_sessions(sessions, &[]);
        assert_eq!(listed.len(), 2, "nothing nested is listed");
        assert_eq!(
            listed
                .iter()
                .filter_map(|session| claude_session_stem_id(&session.path))
                .collect::<BTreeSet<_>>(),
            [first, second]
                .map(str::to_string)
                .into_iter()
                .collect::<BTreeSet<_>>(),
            "both top-level conversations are listed"
        );
    }

    #[test]
    #[ignore = "reads local Codex metadata twice; outputs counts only"]
    fn real_codex_inventory_coverage() {
        let source = discovery_sources()
            .into_iter()
            .find(|source| source.kind == "codex_sessions" && source.path.is_dir());
        require_real_data!(
            source.is_some(),
            "the real Codex sessions directory is unavailable",
        );
        let source = source.expect("Codex source checked by require_real_data");
        let files = bounded_metadata_files(&source.path, SOURCE_SCAN_DEPTH, SOURCE_SCAN_MAX_FILES);
        require_real_data!(
            !files.is_empty(),
            "the real Codex sessions directory is empty"
        );
        let mut previous = BTreeSet::new();
        for run in 1..=2 {
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let started = Instant::now();
            let inspected = scan_text_metadata_files(
                &files,
                &source,
                &mut candidates,
                &mut sessions,
                SOURCE_SCAN_BUDGET,
            );
            let identities = sessions.keys().cloned().collect::<BTreeSet<_>>();
            require_real_data!(
                !identities.is_empty(),
                "the real Codex metadata produced no sessions",
            );
            eprintln!("run={run} available_files={} inspected={inspected} sessions={} elapsed_ms={} symmetric_difference={}",
                files.len(), identities.len(), started.elapsed().as_millis(),
                if run == 1 { 0 } else { identities.symmetric_difference(&previous).count() });
            previous = identities;
        }
    }

    #[test]
    #[ignore = "reads configured local app metadata; run explicitly for startup profiling"]
    fn real_session_inventory_timing() {
        let report = discover_session_inventory(
            &[],
            DiscoveryOptions {
                limit: 500,
                session_limit: 0,
                include_loose_sessions: true,
                include_agents: false,
                include_technical_candidates: false,
            },
        );
        require_real_data!(
            report.total_candidates > 0 || report.total_sessions > 0,
            "the configured AI app stores produced no real inventory",
        );
        eprintln!(
            "session_inventory_ms={} candidates={} sessions={} skipped_folders={}",
            report.duration_ms,
            report.total_candidates,
            report.total_sessions,
            report
                .searched_locations
                .iter()
                .filter(|source| source
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("doesn't search whole folders")))
                .count()
        );
    }

    /// Explicit local diagnostic: timing/counts only, never paths or conversation bodies.
    #[test]
    #[ignore = "reads configured local app metadata; run explicitly for discovery profiling"]
    fn real_discovery_stage_timings() {
        let started = Instant::now();
        let sources = discovery_sources();
        require_real_data!(
            sources
                .iter()
                .any(|source| discovery_metadata_entry_exists(&source.path)),
            "no configured real discovery source is available",
        );
        eprintln!("source_enumeration_ms={}", started.elapsed().as_millis());
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        for source in sources {
            if !discovery_metadata_entry_exists(&source.path)
                || (source.mode == SourceMode::KnownFolder && is_cloud_backed_path(&source.path))
                || is_explicit_skill_source(&source)
            {
                continue;
            }
            eprintln!("begin_source={}", source.kind);
            let stage = Instant::now();
            scan_discovery_source(&source, &mut candidates, &mut sessions);
            eprintln!(
                "end_source={} elapsed_ms={} candidates={} sessions={}",
                source.kind,
                stage.elapsed().as_millis(),
                candidates.len(),
                sessions.len()
            );
        }
        eprintln!("begin_registries");
        let stage = Instant::now();
        add_all_registry_projects(&mut candidates);
        eprintln!("end_registries_ms={}", stage.elapsed().as_millis());
        let stage = Instant::now();
        let sessions = finalize_sessions(sessions, &[]);
        require_real_data!(
            !candidates.is_empty() || !sessions.is_empty(),
            "the configured real discovery sources produced no projects or sessions",
        );
        eprintln!(
            "finalize_sessions_ms={} sessions={} total_ms={}",
            stage.elapsed().as_millis(),
            sessions.len(),
            started.elapsed().as_millis()
        );
    }

    /// On-disk shape of one listed session, for the count-only breakdown below.
    /// Never returns a name, id or path — only a fixed class label.
    fn diagnostic_session_shape(session: &SessionDiscoveryCandidate) -> String {
        if let Some((_, fragment)) = session.path.rsplit_once('#') {
            let prefix = fragment.split('=').next().unwrap_or("fragment");
            return format!("fragment:{prefix}");
        }
        let path = Path::new(&session.path);
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("none")
            .to_ascii_lowercase();
        if session.source_kind.starts_with("codex") {
            let class = read_session_prefix(path, SOURCE_FILE_BYTES)
                .and_then(|text| {
                    let line = text.lines().next()?.to_string();
                    serde_json::from_str::<serde_json::Value>(&line).ok()
                })
                .map(|value| {
                    let source = value
                        .get("payload")
                        .and_then(|payload| payload.get("source"));
                    match source {
                        Some(serde_json::Value::Object(map)) if map.contains_key("subagent") => {
                            "rollout:subagent"
                        }
                        Some(serde_json::Value::String(kind)) if kind == "exec" => "rollout:exec",
                        Some(serde_json::Value::String(_)) => "rollout:interactive",
                        _ => "rollout:no-source",
                    }
                })
                .unwrap_or("rollout:unreadable");
            return class.to_string();
        }
        let components = path_components_lower(path);
        for marker in ["subagents", "workflows", "tool-results", "memory"] {
            if components.iter().any(|component| component == marker) {
                return format!("nested:{marker}:{extension}");
            }
        }
        if session.source_kind == "claude_code_projects" {
            let depth_below_projects = components
                .iter()
                .rposition(|component| component == "projects")
                .map(|index| components.len() - index - 1)
                .unwrap_or(0);
            return format!("claude:depth{depth_below_projects}:{extension}");
        }
        format!("file:{extension}")
    }

    /// Explicit local diagnostic (`--ignored --nocapture`): the sources the sidebar's
    /// session inventory scans, run with the per-scan folder memo off, on, off, on (so
    /// both are measured warm and under the same load). Prints per-source time, which
    /// sources were cut off, and whether both runs found the same sessions and project
    /// folders. Counts and timings only.
    #[test]
    #[ignore = "reads configured local app metadata; outputs counts and timings only"]
    fn real_scan_folder_memo_before_after() {
        let options = DiscoveryOptions {
            limit: 500,
            session_limit: 0,
            include_loose_sessions: true,
            include_agents: false,
            include_technical_candidates: false,
        };
        let sources = discovery_sources()
            .into_iter()
            .filter(|source| {
                source.mode != SourceMode::KnownFolder
                    && discovery_metadata_entry_exists(&source.path)
                    && (options.include_technical_candidates || !is_explicit_skill_source(source))
            })
            .collect::<Vec<_>>();
        require_real_data!(
            !sources.is_empty(),
            "no configured real session source is available for memo comparison",
        );
        let mut results: Vec<(BTreeSet<String>, BTreeSet<String>)> = Vec::new();
        for (round, memo_on) in [false, true, false, true].into_iter().enumerate() {
            let _memo = memo_on.then(ScanFolderMemo::enter);
            let started = Instant::now();
            let mut candidates = BTreeMap::new();
            let mut sessions = BTreeMap::new();
            let mut slow = Vec::new();
            let mut cut_off = Vec::new();
            for source in &sources {
                let source_started = Instant::now();
                if scan_discovery_source(source, &mut candidates, &mut sessions).is_some() {
                    cut_off.push(source.kind.clone());
                }
                let elapsed = source_started.elapsed().as_millis();
                if elapsed >= 1_000 {
                    slow.push(format!("{}={elapsed}ms", source.kind));
                }
            }
            let total_ms = started.elapsed().as_millis();
            let mut finalized = finalize_sessions(sessions, &[]);
            filter_sessions_by_options(&mut finalized, &options);
            eprintln!(
                "round={round} memo={} total_ms={total_ms} sessions={} candidates={} slow=[{}] cut_off=[{}]",
                if memo_on { "on " } else { "off" },
                finalized.len(),
                candidates.len(),
                slow.join(" "),
                cut_off.join(" ")
            );
            results.push((
                finalized
                    .iter()
                    .map(|session| candidate_key(Path::new(&session.path)))
                    .collect(),
                candidates.keys().cloned().collect(),
            ));
        }
        require_real_data!(
            results
                .iter()
                .any(|(sessions, candidates)| !sessions.is_empty() || !candidates.is_empty()),
            "the configured real sources produced no memo-comparison data",
        );
        for (off, on) in [(0, 1), (2, 3)] {
            eprintln!(
                "rounds {off} vs {on}: sessions_differ={} candidates_differ={}",
                results[off].0.symmetric_difference(&results[on].0).count(),
                results[off].1.symmetric_difference(&results[on].1).count()
            );
        }
    }

    /// Explicit local diagnostic (`--ignored --nocapture`): the SAME call the sidebar
    /// makes on launch (session inventory, uncapped, loose on), broken down by source
    /// kind, association and on-disk shape. Counts only, never paths, titles or bodies.
    #[test]
    #[ignore = "reads configured local app metadata; outputs counts only"]
    fn real_session_inventory_shape_breakdown() {
        for include_agents in [false, true] {
            let report = discover_session_inventory(
                &[],
                DiscoveryOptions {
                    limit: 500,
                    session_limit: 0,
                    include_loose_sessions: true,
                    include_agents,
                    include_technical_candidates: false,
                },
            );
            require_real_data!(
                !report.sessions.is_empty(),
                "the configured AI app stores produced no real sessions for the shape breakdown",
            );
            eprintln!(
                "== include_agents={include_agents} wsl_gate={} total_sessions={} duration_ms={}",
                wsl_scan_enabled(),
                report.total_sessions,
                report.duration_ms
            );
            for source in report
                .searched_locations
                .iter()
                .filter(|source| source.scan_limited)
            {
                eprintln!(
                    "  cut off: {} conversations_may_be_missing={} ran_out_of_time={}",
                    source.source_kind, source.conversations_may_be_missing, source.ran_out_of_time
                );
            }
            let mut by_shape: BTreeMap<String, usize> = BTreeMap::new();
            let mut by_app: BTreeMap<String, usize> = BTreeMap::new();
            for session in &report.sessions {
                *by_app.entry(session.session_kind.clone()).or_default() += 1;
                let key = format!(
                    "{} | {} | {}",
                    session.source_kind,
                    session.association,
                    diagnostic_session_shape(session)
                );
                *by_shape.entry(key).or_default() += 1;
            }
            eprintln!("-- by app --");
            for (app, count) in by_app {
                eprintln!("{count:>6}  {app}");
            }
            eprintln!("-- by source kind | association | shape --");
            for (key, count) in by_shape {
                eprintln!("{count:>6}  {key}");
            }
        }
    }

    /// Explicit local diagnostic (`--ignored --nocapture`): reconciles the Claude
    /// desktop app's session files with the Claude Code transcripts they wrap, and
    /// explains any top-level transcript the inventory does not list. Counts only.
    #[test]
    #[ignore = "reads configured local app metadata; outputs counts only"]
    fn real_claude_desktop_and_transcript_reconciliation() {
        let report = discover_session_inventory(
            &[],
            DiscoveryOptions {
                limit: 500,
                session_limit: 0,
                include_loose_sessions: true,
                include_agents: false,
                include_technical_candidates: false,
            },
        );
        let listed_transcripts = report
            .sessions
            .iter()
            .filter(|session| session.source_kind == "claude_code_projects")
            .filter_map(|session| claude_session_stem_id(&session.path))
            .collect::<BTreeSet<_>>();
        let projects_root = discovery_sources()
            .into_iter()
            .find(|source| source.kind == "claude_code_projects")
            .map(|source| source.path);
        require_real_data!(
            projects_root.as_ref().is_some_and(|path| path.is_dir()),
            "the real Claude Code projects directory is unavailable",
        );
        let projects_root = projects_root.expect("Claude source checked by require_real_data");
        let mut on_disk = 0_usize;
        let mut unlisted: BTreeMap<&str, usize> = BTreeMap::new();
        let mut disk_stems = BTreeSet::new();
        for project in fs::read_dir(&projects_root).into_iter().flatten().flatten() {
            for entry in fs::read_dir(project.path()).into_iter().flatten().flatten() {
                let path = entry.path();
                let Some(stem) = claude_session_stem_id(&path.to_string_lossy()) else {
                    continue;
                };
                if !path.is_file() {
                    continue;
                }
                on_disk += 1;
                disk_stems.insert(stem.clone());
                if listed_transcripts.contains(&stem) {
                    continue;
                }
                let reason = match probe_session_cwd(&path) {
                    None => "no cwd recorded",
                    Some(cwd) if !cwd.is_dir() => "cwd no longer exists",
                    Some(cwd) if is_agent_scratch_path(&cwd) => "cwd is a dated scratch folder",
                    Some(cwd) if is_internal_ai_state_candidate_path(&cwd) => {
                        "cwd is inside AI app state"
                    }
                    Some(cwd) if !is_explicit_session_cwd_link_path(&cwd) => {
                        "cwd is not a project folder"
                    }
                    Some(_) => "other",
                };
                *unlisted.entry(reason).or_default() += 1;
            }
        }
        require_real_data!(
            on_disk > 0,
            "the real Claude Code projects store has no transcripts"
        );
        eprintln!(
            "claude transcripts: on_disk_top_level={on_disk} listed={} unlisted={}",
            listed_transcripts.len(),
            unlisted.values().sum::<usize>()
        );
        for (reason, count) in &unlisted {
            eprintln!("{count:>6}  unlisted: {reason}");
        }
        let mut wrappers: BTreeMap<String, usize> = BTreeMap::new();
        for session in report
            .sessions
            .iter()
            .filter(|session| is_claude_desktop_session_kind(&session.source_kind))
        {
            let class = match claude_desktop_wrapped_session_id(Path::new(&session.path)) {
                None => "without a Claude Code session id",
                Some(id) if listed_transcripts.contains(&id) => "whose transcript is ALSO listed",
                Some(id) if disk_stems.contains(&id) => "whose transcript exists but is unlisted",
                Some(_) => "whose transcript is missing",
            };
            *wrappers
                .entry(format!("{} row {class}", session.source_kind))
                .or_default() += 1;
        }
        for (class, count) in &wrappers {
            eprintln!("{count:>6}  {class}");
        }
    }

    /// Optional local smoke check (run with `--ignored --nocapture`). The expected
    /// Codex cwd is supplied by the operator so repository source never records a
    /// private project name. Its descendants must not become independent roots.
    #[test]
    #[ignore]
    fn configured_session_cwd_discovery() {
        let home = home_dir();
        require_real_data!(home.is_some(), "the home directory is unavailable");
        let home = home.expect("home checked by require_real_data");
        let expected = std::env::var("CODE_HANGAR_TEST_SESSION_CWD");
        require_real_data!(
            expected.is_ok(),
            "set CODE_HANGAR_TEST_SESSION_CWD to an existing real session cwd",
        );
        let expected = PathBuf::from(expected.expect("session cwd checked by require_real_data"));
        require_real_data!(
            expected.is_dir(),
            "CODE_HANGAR_TEST_SESSION_CWD is not an existing directory",
        );
        let claude = claude_project_roots(&home);
        let codex = codex_session_project_roots(&home);
        eprintln!("CLAUDE roots ({}):", claude.len());
        for p in &claude {
            eprintln!("  {}", p.display());
        }
        eprintln!("CODEX session roots ({}):", codex.len());
        for p in &codex {
            eprintln!("  {}", p.display());
        }
        assert!(
            !claude.is_empty(),
            "expected at least one Claude project root"
        );
        let codex_keys: std::collections::HashSet<String> =
            codex.iter().map(|p| candidate_key(p)).collect();
        assert!(
            codex
                .iter()
                .any(|path| candidate_key(path) == candidate_key(&expected)),
            "the configured Codex session cwd should be a discovered root"
        );
        let expected_key = candidate_key(&expected);
        assert!(
            codex_keys.iter().all(|key| {
                key == &expected_key || !key.starts_with(&(expected_key.clone() + "\\"))
            }),
            "descendants of the configured cwd must not become Codex roots"
        );
    }

    /// Real-data smoke check (run with `--ignored --nocapture`): scans this machine's
    /// `~/.claude/projects` and asserts the Claude Code conversations are now LISTED as
    /// sessions linked to their project (previously `claude_code_projects` was not a
    /// listable kind, so the live conversation never surfaced).
    #[test]
    #[ignore]
    fn real_claude_sessions_are_listed() {
        let home = home_dir();
        require_real_data!(home.is_some(), "the home directory is unavailable");
        let home = home.expect("home checked by require_real_data");
        let source = DiscoverySource {
            kind: "claude_code_projects".to_string(),
            label: "Claude Code projects".to_string(),
            path: home.join(".claude").join("projects"),
            detail: None,
            mode: SourceMode::TextMetadata,
        };
        require_real_data!(
            source.path.is_dir(),
            "the real Claude Code projects directory is unavailable",
        );
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let finalized = finalize_sessions(sessions, &[]);
        let linked = finalized
            .iter()
            .filter(|s| !s.linked_project_paths.is_empty())
            .count();
        eprintln!(
            "Claude sessions listed: {} ({} linked to a project)",
            finalized.len(),
            linked
        );
        for s in finalized.iter().take(6) {
            eprintln!("  {} -> {:?}", s.path, s.linked_project_paths);
        }
        assert!(
            !finalized.is_empty(),
            "Claude Code conversations should now be listed as sessions"
        );
        assert!(
            linked > 0,
            "at least one Claude session should link to its project cwd"
        );
    }

    #[test]
    #[ignore = "depends on the local user's real Hermes state database"]
    fn real_hermes_state_transcript_is_readable() {
        let source = discovery_sources()
            .into_iter()
            .find(|source| source.mode == SourceMode::HermesState && source.path.is_file());
        require_real_data!(
            source.is_some(),
            "an installed Hermes state.db source is unavailable",
        );
        let source = source.expect("Hermes source checked by require_real_data");
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_hermes_state_source(&source, &mut candidates, &mut sessions);
        let session = finalize_sessions(sessions, &[])
            .into_iter()
            .find(|session| session.path.contains("#hermes-session="))
            .expect("at least one durable Hermes conversation");
        let session_id = session
            .path
            .rsplit_once("#hermes-session=")
            .map(|(_, value)| value)
            .expect("Hermes session fragment");
        let (transcript, _) =
            hermes_session_transcript(&source.path, session_id, HERMES_TRANSCRIPT_MAX_BYTES)
                .expect("read one Hermes transcript");

        assert!(!transcript.trim().is_empty());
        assert!(transcript.contains("\"role\""));
    }

    // --- C1: Cursor in-IDE (Composer/agent) conversations ----------------------

    /// Build a minimal Cursor `state.vscdb` in the REAL shape: an `ItemTable(key,
    /// value)` holding the JSON metadata rows this reader consumes, plus a
    /// `cursorDiskKV(key, value)` with a couple of `agentKv:blob:<sha256>` rows in the
    /// real encodings we observed (one JSON message bubble, one protobuf record) — the
    /// reader must ignore those content blobs entirely and never choke on them.
    fn write_synthetic_cursor_state_db(
        path: &Path,
        composer_headers: &serde_json::Value,
        projects: Option<&serde_json::Value>,
        membership: Option<&serde_json::Value>,
    ) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES ('composer.composerHeaders', ?1)",
            rusqlite::params![composer_headers.to_string()],
        )
        .unwrap();
        if let Some(projects) = projects {
            conn.execute(
                "INSERT INTO ItemTable (key, value) VALUES ('glass.localAgentProjects.v1', ?1)",
                rusqlite::params![projects.to_string()],
            )
            .unwrap();
        }
        if let Some(membership) = membership {
            conn.execute(
                "INSERT INTO ItemTable (key, value) VALUES ('glass.localAgentProjectMembership.v1', ?1)",
                rusqlite::params![membership.to_string()],
            )
            .unwrap();
        }
        // A JSON message bubble (real agentKv encoding #1): must be ignored.
        let bubble = serde_json::json!({ "role": "user", "content": "unused", "id": "x" });
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                format!("agentKv:blob:{}", "a".repeat(64)),
                bubble.to_string().into_bytes()
            ],
        )
        .unwrap();
        // A protobuf record (real agentKv encoding #2, first byte 0x0a): must be ignored.
        let mut pb = Vec::new();
        push_len_delimited(&mut pb, 1, b"unused protobuf record");
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            rusqlite::params![format!("agentKv:blob:{}", "b".repeat(64)), pb],
        )
        .unwrap();
    }

    /// A VS Code `Uri`-shaped JSON object for a Windows directory, mirroring the real
    /// `workspaceIdentifier.uri` / `workspace.uri` shape (`fsPath` + posix `path`).
    fn cursor_uri_json(dir: &Path) -> serde_json::Value {
        let fs_path = dir.to_string_lossy().to_string();
        let posix = format!("/{}", fs_path.replace('\\', "/"));
        serde_json::json!({
            "$mid": 1,
            "fsPath": fs_path,
            "path": posix,
            "scheme": "file",
        })
    }

    #[test]
    fn cursor_ide_conversations_extract_id_title_and_cwd() {
        // Three composers: one with its own workspace uri, one linked only via the
        // project membership, and one untitled loose draft.
        let dir = tempdir_projectlike();
        let own = dir.path().join("OwnWorkspace");
        let proj = dir.path().join("ProjectRoot");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&proj).unwrap();

        let headers = serde_json::json!({
            "allComposers": [
                {
                    "composerId": "11111111-1111-4111-8111-111111111111",
                    "name": "Fix the parser",
                    "createdAt": 1_700_000_000_000i64,
                    "workspaceIdentifier": { "id": "ws-a", "uri": cursor_uri_json(&own) },
                },
                {
                    "composerId": "22222222-2222-4222-8222-222222222222",
                    "subtitle": "Refactor titles",
                    "createdAt": 1_700_000_100_000i64,
                    // No self uri: must resolve via membership -> project.
                    "workspaceIdentifier": { "id": "ws-hash-only" },
                },
                {
                    "composerId": "33333333-3333-4333-8333-333333333333",
                    "createdAt": 1_700_000_200_000i64,
                    "workspaceIdentifier": { "id": "ws-none" },
                },
            ]
        });
        let membership = serde_json::json!({
            "22222222-2222-4222-8222-222222222222": "proj-1"
        });

        let mut project_paths = BTreeMap::new();
        project_paths.insert("proj-1".to_string(), proj.clone());
        let conversations =
            cursor_ide_conversations_from_json(&headers, &membership, &project_paths);

        assert_eq!(conversations.len(), 3);
        // #1: own workspace uri.
        assert_eq!(conversations[0].id, "11111111-1111-4111-8111-111111111111");
        assert_eq!(conversations[0].title.as_deref(), Some("Fix the parser"));
        assert_eq!(conversations[0].cwd.as_deref(), Some(own.as_path()));
        // #2: title from subtitle, cwd from project membership fallback.
        assert_eq!(conversations[1].title.as_deref(), Some("Refactor titles"));
        assert_eq!(conversations[1].cwd.as_deref(), Some(proj.as_path()));
        // #3: untitled, no cwd -> loose.
        assert_eq!(conversations[2].title, None);
        assert_eq!(conversations[2].cwd, None);
    }

    #[test]
    #[cfg(windows)]
    fn cursor_ide_chats_source_lists_sessions_with_stable_identity() {
        let dir = tempdir_projectlike();
        let own = dir.path().join("CursorProj");
        fs::create_dir_all(&own).unwrap();
        let headers = serde_json::json!({
            "allComposers": [
                {
                    "composerId": "aaaaaaaa-1111-4111-8111-111111111111",
                    "name": "Linked chat",
                    "workspaceIdentifier": { "id": "ws", "uri": cursor_uri_json(&own) },
                },
                {
                    "composerId": "bbbbbbbb-2222-4222-8222-222222222222",
                    // Untitled, no resolvable workspace -> loose.
                    "workspaceIdentifier": { "id": "ws2" },
                },
            ]
        });
        let db = dir.path().join("state.vscdb");
        write_synthetic_cursor_state_db(&db, &headers, None, None);

        let source = DiscoverySource {
            kind: "cursor_ide_chats".to_string(),
            label: "Cursor in-IDE conversations".to_string(),
            path: db.clone(),
            detail: None,
            mode: SourceMode::CursorIdeChats,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);

        assert_eq!(sessions.len(), 2, "both conversations listed (one loose)");
        let linked = sessions
            .iter()
            .find(|s| s.display_name == "Linked chat")
            .expect("named, linked session present");
        assert_eq!(linked.association, "unregistered_project_reference");
        assert!(linked
            .path
            .contains("#cursor-ide-chat=aaaaaaaa-1111-4111-8111-111111111111"));
        assert_eq!(
            linked.linked_project_paths,
            vec![display_path(&own)],
            "session links to its workspace"
        );
        // The linked workspace also became a project candidate.
        assert!(candidates
            .keys()
            .any(|k| k.eq_ignore_ascii_case(&candidate_key(&own))));

        let loose = sessions
            .iter()
            .find(|s| s.path.contains("bbbbbbbb-2222-4222-8222-222222222222"))
            .expect("loose draft present");
        assert_eq!(loose.association, "loose_session");
        assert!(loose.linked_project_paths.is_empty());
    }

    #[test]
    #[cfg(windows)]
    fn cursor_ide_chats_source_links_via_project_membership() {
        // A conversation with no self workspace uri must still link to a project
        // through `glass.localAgentProjectMembership.v1` + `glass.localAgentProjects.v1`
        // (exercises `cursor_project_paths` and the membership fallback end to end).
        let dir = tempdir_projectlike();
        let proj = dir.path().join("MemberProj");
        fs::create_dir_all(&proj).unwrap();
        let headers = serde_json::json!({
            "allComposers": [
                {
                    "composerId": "cccccccc-3333-4333-8333-333333333333",
                    "name": "Member chat",
                    "workspaceIdentifier": { "id": "hash-only" },
                }
            ]
        });
        let projects = serde_json::json!([
            { "id": "proj-9", "name": "MemberProj", "workspace": { "uri": cursor_uri_json(&proj) } }
        ]);
        let membership = serde_json::json!({ "cccccccc-3333-4333-8333-333333333333": "proj-9" });
        let db = dir.path().join("state.vscdb");
        write_synthetic_cursor_state_db(&db, &headers, Some(&projects), Some(&membership));

        let source = DiscoverySource {
            kind: "cursor_ide_chats".to_string(),
            label: "Cursor in-IDE conversations".to_string(),
            path: db,
            detail: None,
            mode: SourceMode::CursorIdeChats,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].association, "unregistered_project_reference");
        assert_eq!(sessions[0].linked_project_paths, vec![display_path(&proj)]);
    }

    #[test]
    fn cursor_ide_chat_distinct_conversations_do_not_collapse() {
        // Two distinct conversations sharing everything but the composerId must stay
        // separate; the same conversation reached twice folds.
        fn convo(id: &str) -> SessionDiscoveryCandidate {
            SessionDiscoveryCandidate {
                path: format!("C:/state.vscdb#cursor-ide-chat={id}"),
                display_name: "Same title".to_string(),
                source_kind: "cursor_ide_chats".to_string(),
                source_label: "Cursor in-IDE conversations".to_string(),
                session_kind: "Cursor".to_string(),
                confidence: "High".to_string(),
                linked_project_paths: vec!["C:/proj".to_string()],
                linked_registered_project_ids: Vec::new(),
                association: "unregistered_project_reference".to_string(),
                modified_ms: Some(1),
            }
        }
        let a = convo("11111111-1111-4111-8111-111111111111");
        let b = convo("22222222-2222-4222-8222-222222222222");
        assert_ne!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&b),
            "distinct in-IDE conversations must not collapse"
        );
        let a_again = convo("11111111-1111-4111-8111-111111111111");
        assert_eq!(
            session_visible_identity_key(&a),
            session_visible_identity_key(&a_again),
            "the same conversation re-read folds to one identity"
        );
    }

    #[test]
    fn cursor_ide_chats_source_is_noop_when_db_absent_or_empty() {
        // Absent file: clean no-op.
        let dir = tempdir().unwrap();
        let missing = dir.path().join("nope.vscdb");
        let source = DiscoverySource {
            kind: "cursor_ide_chats".to_string(),
            label: "Cursor in-IDE conversations".to_string(),
            path: missing,
            detail: None,
            mode: SourceMode::CursorIdeChats,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        assert!(sessions.is_empty() && candidates.is_empty());

        // DB present but no composer.composerHeaders row: still a clean no-op.
        let db = dir.path().join("empty.vscdb");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        drop(conn);
        let source = DiscoverySource { path: db, ..source };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        assert!(sessions.is_empty() && candidates.is_empty());
    }

    #[test]
    fn cursor_uri_to_path_decodes_all_three_shapes() {
        // fsPath (native) wins first.
        let uri = serde_json::json!({ "fsPath": "C:\\AI\\Proj", "path": "/c:/AI/Proj" });
        assert_eq!(
            cursor_uri_to_path(&uri),
            Some(PathBuf::from("C:\\AI\\Proj"))
        );
        // posix path when no fsPath.
        let uri = serde_json::json!({ "path": "/d:/Work/App" });
        assert_eq!(
            cursor_uri_to_path(&uri),
            Some(PathBuf::from("D:\\Work\\App"))
        );
        // external file:// URI when neither of the above is present.
        let uri = serde_json::json!({ "external": "file:///c%3A/Work/CodeHangar" });
        assert_eq!(
            cursor_uri_to_path(&uri),
            Some(PathBuf::from("C:\\Work\\CodeHangar"))
        );
        // A non-path uri object yields nothing.
        assert_eq!(
            cursor_uri_to_path(&serde_json::json!({ "scheme": "vscode" })),
            None
        );
    }

    #[test]
    #[ignore = "depends on the local user's real Cursor state.vscdb"]
    fn real_cursor_ide_chats_report_count() {
        let source = discovery_sources()
            .into_iter()
            .find(|source| source.mode == SourceMode::CursorIdeChats && source.path.is_file());
        require_real_data!(
            source.is_some(),
            "an installed Cursor state.vscdb source is unavailable",
        );
        let source = source.expect("Cursor source checked by require_real_data");
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);
        let linked = sessions
            .iter()
            .filter(|s| !s.linked_project_paths.is_empty())
            .count();
        // Counts only — never any conversation content.
        println!(
            "[real] cursor in-IDE conversations surfaced: {} ({} linked to a project)",
            sessions.len(),
            linked
        );
        assert!(
            !sessions.is_empty(),
            "the real machine has in-IDE Cursor conversations"
        );
        // Every session carries a stable per-conversation identity fragment.
        assert!(sessions
            .iter()
            .all(|s| s.path.contains("#cursor-ide-chat=")));
    }

    // --- C1b: Cursor in-IDE conversation TRANSCRIPT (preview) ------------------

    /// FIX 2 robustness: `ItemTable.value` is declared BLOB. Prove `cursor_item_json`
    /// parses the JSON whether the cell is stored as SQLite text OR as a blob — a typed
    /// `get::<String>`/`get::<Vec<u8>>` would drop the conversations on the other type.
    #[test]
    fn cursor_item_json_reads_both_text_and_blob_cells() {
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value BLOB);")
            .unwrap();
        let json = serde_json::json!({ "allComposers": [{ "composerId": "c1" }] });
        // Row stored as TEXT (how Cursor writes it today).
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES ('as_text', ?1)",
            rusqlite::params![json.to_string()],
        )
        .unwrap();
        // Same JSON stored as a real BLOB cell (a plausible future encoding).
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES ('as_blob', ?1)",
            rusqlite::params![json.to_string().into_bytes()],
        )
        .unwrap();

        let from_text = cursor_item_json(&conn, "as_text").expect("text cell parses");
        let from_blob = cursor_item_json(&conn, "as_blob").expect("blob cell parses");
        assert_eq!(from_text, json);
        assert_eq!(from_blob, json, "a BLOB-stored JSON value must still parse");
    }

    /// Insert one `composerData:<id>` record plus its `bubbleId:<id>:<bubbleId>` rows
    /// into a synthetic `cursorDiskKV`, in the REAL shape observed on a live machine:
    /// the composer's `fullConversationHeadersOnly` is the ordered list of
    /// `{ bubbleId, type }` (1=user, 2=assistant); each bubble row holds the message.
    /// `bubbles` is `(bubbleId, type, value_bytes)` so a test can inject a JSON bubble,
    /// an empty tool-call bubble, or a protobuf/undecodable blob.
    fn write_cursor_composer_with_bubbles(
        path: &Path,
        composer_id: &str,
        title: Option<&str>,
        bubbles: &[(&str, i64, Vec<u8>)],
    ) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE IF NOT EXISTS cursorDiskKV (key TEXT PRIMARY KEY, value BLOB);",
        )
        .unwrap();
        // composerHeaders row carries the title used as the preview display name.
        let mut header = serde_json::json!({ "composerId": composer_id });
        if let Some(title) = title {
            header["name"] = serde_json::json!(title);
        }
        let headers = serde_json::json!({ "allComposers": [header] });
        conn.execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES ('composer.composerHeaders', ?1)",
            rusqlite::params![headers.to_string()],
        )
        .unwrap();
        // The ordered header list the reader walks to find each message, in order.
        let ordered: Vec<serde_json::Value> = bubbles
            .iter()
            .map(|(id, kind, _)| serde_json::json!({ "bubbleId": id, "type": kind }))
            .collect();
        let record = serde_json::json!({
            "composerId": composer_id,
            "fullConversationHeadersOnly": ordered,
        });
        conn.execute(
            "INSERT OR REPLACE INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                format!("composerData:{composer_id}"),
                record.to_string().into_bytes()
            ],
        )
        .unwrap();
        for (id, _kind, value) in bubbles {
            conn.execute(
                "INSERT OR REPLACE INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                rusqlite::params![format!("bubbleId:{composer_id}:{id}"), value],
            )
            .unwrap();
        }
    }

    /// A JSON message bubble as Cursor stores it: the readable reply is in `text`.
    fn cursor_text_bubble(kind: i64, text: &str) -> Vec<u8> {
        serde_json::json!({ "type": kind, "text": text })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn cursor_changes_decode_only_recorded_edit_diff_fields() {
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let composer = "dddddddd-4444-4444-8444-444444444444";
        let tool = serde_json::json!({
            "toolFormerData": {
                "name": "edit_file_v2",
                "params": serde_json::json!({
                    "relativeWorkspacePath": "src/main.ts",
                    "streamingContent": "ignored full replacement"
                }).to_string(),
                "additionalData": {
                    "precomputedDiff": {
                        "lines": [
                            { "type": "removed", "content": "old", "originalLineNumber": 12 },
                            { "type": "added", "content": "new", "modifiedLineNumber": 12 },
                            { "type": "unchanged", "content": "tail" }
                        ]
                    }
                }
            }
        })
        .to_string()
        .into_bytes();
        write_cursor_composer_with_bubbles(
            &db,
            composer,
            Some("Recorded edit"),
            &[
                ("user", 1, cursor_text_bubble(1, "Change the value")),
                ("tool", 2, tool),
            ],
        );

        let changes = cursor_ide_chat_changes(&db, composer).expect("Cursor recorded changes");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "src/main.ts");
        assert_eq!(changes[0].request.as_deref(), Some("Change the value"));
        assert_eq!(changes[0].lines[0].old_line, Some(12));
        assert_eq!(changes[0].lines[0].new_line, None);
        assert_eq!(changes[0].lines[1].old_line, None);
        assert_eq!(changes[0].lines[1].new_line, Some(12));
        assert_eq!(changes[0].lines[2].kind, "context");
        assert_eq!(changes[0].lines[2].old_line, None);
        assert_eq!(changes[0].lines[2].new_line, None);
    }

    #[test]
    fn cursor_transcript_renders_ordered_role_labelled_turns() {
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let composer = "aaaaaaaa-1111-4111-8111-111111111111";
        write_cursor_composer_with_bubbles(
            &db,
            composer,
            Some("Fix the parser"),
            &[
                ("b1", 1, cursor_text_bubble(1, "first user question")),
                ("b2", 2, cursor_text_bubble(2, "assistant answer one")),
                ("b3", 1, cursor_text_bubble(1, "second user question")),
            ],
        );

        let CursorChatTranscript::Rendered { text, truncated } =
            cursor_ide_chat_transcript(&db, composer, CURSOR_IDE_TRANSCRIPT_MAX_BYTES)
        else {
            panic!("transcript should render");
        };
        assert!(!truncated);
        // Role-labelled, blank-line-separated, in stored (chronological) order.
        let expected = "## User\n\nfirst user question\n\n\
                        ## Assistant\n\nassistant answer one\n\n\
                        ## User\n\nsecond user question";
        assert_eq!(text, expected);
        // The composer title is available for the display name.
        assert_eq!(
            cursor_ide_chat_title(&db, composer).as_deref(),
            Some("Fix the parser")
        );
    }

    #[test]
    fn cursor_transcript_handles_protobuf_and_empty_bubbles() {
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let composer = "bbbbbbbb-2222-4222-8222-222222222222";

        // A protobuf/undecodable bubble that DOES carry readable UTF-8 in a
        // length-delimited field -> that text is salvaged, not a placeholder.
        let mut readable_pb = Vec::new();
        push_len_delimited(
            &mut readable_pb,
            1,
            "salvaged protobuf reply text".as_bytes(),
        );
        // A protobuf bubble with NO readable text (a varint field only) -> placeholder.
        // Tag = (field 2 << 3) | wire-type 0 (varint) = 16.
        let mut opaque_pb = Vec::new();
        push_varint(&mut opaque_pb, 16);
        push_varint(&mut opaque_pb, 42);
        // An empty JSON tool-call bubble (no `text`) -> skipped entirely, no empty turn.
        let empty_json = serde_json::json!({ "type": 2, "toolResults": [] })
            .to_string()
            .into_bytes();

        write_cursor_composer_with_bubbles(
            &db,
            composer,
            None,
            &[
                ("u1", 1, cursor_text_bubble(1, "please do the thing")),
                ("tool", 2, empty_json),
                ("pb1", 2, readable_pb),
                ("pb2", 2, opaque_pb),
            ],
        );

        let CursorChatTranscript::Rendered { text, .. } =
            cursor_ide_chat_transcript(&db, composer, CURSOR_IDE_TRANSCRIPT_MAX_BYTES)
        else {
            panic!("transcript should render despite mixed encodings");
        };
        assert!(text.contains("please do the thing"));
        // The empty tool bubble contributed no turn.
        assert_eq!(text.matches("toolResults").count(), 0);
        // Readable protobuf text was recovered.
        assert!(
            text.contains("salvaged protobuf reply text"),
            "readable UTF-8 in a protobuf bubble should be rendered: {text}"
        );
        // The opaque protobuf bubble degraded to a placeholder, never raw bytes.
        assert!(
            text.contains("_[unrenderable message]_"),
            "an undecodable bubble must degrade to a placeholder: {text}"
        );
    }

    #[test]
    fn cursor_transcript_is_noop_for_missing_composer_or_db() {
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        write_cursor_composer_with_bubbles(
            &db,
            "cccccccc-3333-4333-8333-333333333333",
            Some("Present"),
            &[("b1", 1, cursor_text_bubble(1, "hello"))],
        );

        // Composer id absent from an OPEN store -> Empty (Cursor never persisted a body
        // for it): a calm "no messages" note, never the alarming unreadable-store note.
        assert_eq!(
            cursor_ide_chat_transcript(&db, "does-not-exist", CURSOR_IDE_TRANSCRIPT_MAX_BYTES),
            CursorChatTranscript::Empty
        );
        // Absent DB file -> Unavailable (the store truly can't be opened), never a panic.
        let missing = dir.path().join("nope.vscdb");
        assert_eq!(
            cursor_ide_chat_transcript(
                &missing,
                "cccccccc-3333-4333-8333-333333333333",
                CURSOR_IDE_TRANSCRIPT_MAX_BYTES
            ),
            CursorChatTranscript::Unavailable
        );
        // A zero byte-budget yields Unavailable rather than an empty render.
        assert_eq!(
            cursor_ide_chat_transcript(&db, "cccccccc-3333-4333-8333-333333333333", 0),
            CursorChatTranscript::Unavailable
        );
    }

    #[test]
    fn cursor_transcript_empty_draft_is_distinct_from_unavailable() {
        // An empty draft (composer record present, zero messages) read PERFECTLY — it
        // must report `Empty`, not `Unavailable`, so the UI shows a calm "no messages"
        // note rather than the alarming "couldn't read this store" one. ~1/3 of a real
        // machine's listed Cursor composers are empty drafts.
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let composer = "eeeeeeee-5555-4555-8555-555555555555";
        write_cursor_composer_with_bubbles(&db, composer, Some("Draft"), &[]);
        assert_eq!(
            cursor_ide_chat_transcript(&db, composer, CURSOR_IDE_TRANSCRIPT_MAX_BYTES),
            CursorChatTranscript::Empty
        );
    }

    #[test]
    fn cursor_transcript_caps_to_newest_messages() {
        // More turns than the message cap: only the newest `max_messages` render, the
        // truncation banner appears, and the OLDEST turn is dropped from the tail.
        let dir = tempdir_projectlike();
        let db = dir.path().join("state.vscdb");
        let composer = "dddddddd-4444-4444-8444-444444444444";
        let bubbles: Vec<(String, i64, Vec<u8>)> = (0..5)
            .map(|i| {
                (
                    format!("b{i}"),
                    if i % 2 == 0 { 1 } else { 2 },
                    cursor_text_bubble(1, &format!("turn number {i}")),
                )
            })
            .collect();
        let refs: Vec<(&str, i64, Vec<u8>)> = bubbles
            .iter()
            .map(|(id, k, v)| (id.as_str(), *k, v.clone()))
            .collect();
        write_cursor_composer_with_bubbles(&db, composer, None, &refs);

        // Cap at 3 messages via the internal renderer (the public fn uses the const cap).
        let record_bytes = {
            let conn = open_discovery_sqlite(&db).unwrap();
            cursor_kv_bytes(&conn, &format!("composerData:{composer}")).unwrap()
        };
        let composer_json: serde_json::Value = serde_json::from_slice(&record_bytes).unwrap();
        let conn = open_discovery_sqlite(&db).unwrap();
        let (text, truncated) = cursor_transcript_from_composer(
            &composer_json,
            |bubble_id| cursor_kv_bytes(&conn, &format!("bubbleId:{composer}:{bubble_id}")),
            3,
            CURSOR_IDE_TRANSCRIPT_MAX_BYTES,
        )
        .expect("capped transcript renders");
        assert!(truncated, "dropping older turns must set truncated");
        assert!(text.contains("Earlier messages are left out"));
        // Newest three (turns 2,3,4) are present; the oldest two (0,1) are gone.
        assert!(text.contains("turn number 4"));
        assert!(text.contains("turn number 2"));
        assert!(!text.contains("turn number 0"));
        assert!(!text.contains("turn number 1"));
    }

    #[test]
    fn cursor_current_header_table_overrides_legacy_and_supplies_title() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.vscdb");
        write_synthetic_cursor_state_db(
            &path,
            &serde_json::json!({"allComposers":[{"composerId":"old"}]}),
            None,
            None,
        );
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE composerHeaders(composerId TEXT, lastUpdatedAt INTEGER, value BLOB)",
        )
        .unwrap();
        assert_eq!(
            cursor_composer_headers(&conn).unwrap()["allComposers"],
            serde_json::json!([])
        );
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let header = serde_json::json!({
            "composerId":"new", "name":"Current conversation",
            "workspaceIdentifier":{"uri":{"fsPath":project.to_string_lossy()}}
        });
        conn.execute(
            "INSERT INTO composerHeaders VALUES ('new', 1, ?1)",
            [header.to_string()],
        )
        .unwrap();
        drop(conn);
        assert_eq!(
            cursor_ide_chat_title(&path, "new").as_deref(),
            Some("Current conversation")
        );
        assert_eq!(cursor_ide_chat_title(&path, "old"), None);
        let source = DiscoverySource {
            kind: "cursor_ide_chats".into(),
            label: "Cursor".into(),
            path,
            detail: None,
            mode: SourceMode::CursorIdeChats,
        };
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_cursor_ide_chats_source(&source, &mut candidates, &mut sessions);
        assert_eq!(sessions.len(), 1);
        let listed = finalize_sessions(sessions, &[]);
        assert_eq!(
            listed[0].linked_project_paths,
            vec![display_path(&canonical_or_original(&project))]
        );
    }

    #[test]
    fn cursor_current_header_limit_retains_newest_records() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE composerHeaders(composerId TEXT, lastUpdatedAt INTEGER, value TEXT)",
        )
        .unwrap();
        let transaction = conn.transaction().unwrap();
        {
            let mut insert = transaction
                .prepare("INSERT INTO composerHeaders VALUES (?1, ?2, ?3)")
                .unwrap();
            for index in 0..10001 {
                let id = format!("chat-{index}");
                insert
                    .execute(rusqlite::params![
                        id,
                        index,
                        serde_json::json!({"composerId":id}).to_string()
                    ])
                    .unwrap();
            }
        }
        transaction.commit().unwrap();
        let headers = cursor_composer_headers(&conn).unwrap();
        let values = headers["allComposers"].as_array().unwrap();
        assert_eq!(values.len(), 10000);
        assert_eq!(values.first().unwrap()["composerId"], "chat-10000");
        assert_eq!(values.last().unwrap()["composerId"], "chat-1");
        assert!(!values.iter().any(|header| header["composerId"] == "chat-0"));
    }

    #[test]
    fn cursor_current_headers_skip_invalid_rows_and_deduplicate() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE composerHeaders(composerId TEXT, lastUpdatedAt INTEGER, value BLOB)",
        )
        .unwrap();
        for (id, bytes) in [
            (
                "valid",
                br#"{"composerId":"valid","name":"Readable"}"#.to_vec(),
            ),
            ("valid", br#"{"composerId":"valid"}"#.to_vec()),
            ("broken", b"{".to_vec()),
            ("mismatch", br#"{"composerId":"other"}"#.to_vec()),
            ("oversized", vec![b' '; 262145]),
            ("", br#"{"composerId":""}"#.to_vec()),
        ] {
            conn.execute(
                "INSERT INTO composerHeaders VALUES (?1, 1, ?2)",
                rusqlite::params![id, bytes],
            )
            .unwrap();
        }
        let headers = cursor_composer_headers(&conn).unwrap();
        assert_eq!(headers["allComposers"].as_array().unwrap().len(), 1);
        assert_eq!(headers["allComposers"][0]["composerId"], "valid");
    }

    #[test]
    fn cursor_headers_missing_or_unknown_schema_remain_unavailable() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(cursor_composer_headers(&conn).is_none());
        conn.execute_batch("CREATE TABLE composerHeaders(unrecognised TEXT)")
            .unwrap();
        assert!(cursor_composer_headers(&conn).is_none());
    }

    #[test]
    #[ignore = "depends on the local user's real Cursor state.vscdb"]
    fn real_cursor_ide_chat_transcript_length() {
        // Pick the real composer with the most messages and render it; report COUNTS
        // and byte length only — never any conversation content.
        let source = discovery_sources()
            .into_iter()
            .find(|source| source.mode == SourceMode::CursorIdeChats && source.path.is_file());
        require_real_data!(
            source.is_some(),
            "an installed Cursor state.vscdb source is unavailable",
        );
        let source = source.expect("Cursor source checked by require_real_data");
        let conn = open_discovery_sqlite(&source.path).unwrap();
        let headers = cursor_composer_headers(&conn).expect("composer headers present");
        let mut best: Option<(String, usize)> = None;
        for composer in headers["allComposers"].as_array().unwrap() {
            let Some(id) = composer.get("composerId").and_then(|v| v.as_str()) else {
                continue;
            };
            if let Some(bytes) = cursor_kv_bytes(&conn, &format!("composerData:{id}")) {
                if let Ok(record) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    let n = record
                        .get("fullConversationHeadersOnly")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    if best.as_ref().map(|(_, m)| n > *m).unwrap_or(true) {
                        best = Some((id.to_string(), n));
                    }
                }
            }
        }
        let (id, header_count) = best.expect("at least one composer with messages");
        match cursor_ide_chat_transcript(&source.path, &id, CURSOR_IDE_TRANSCRIPT_MAX_BYTES) {
            CursorChatTranscript::Rendered { text, truncated } => {
                let turns = text.matches("\n## ").count() + usize::from(text.starts_with("## "));
                println!(
                    "[real] cursor transcript: composer has {header_count} headers -> {} rendered chars, {turns} labelled turns, truncated={truncated}",
                    text.len()
                );
                assert!(!text.is_empty());
            }
            CursorChatTranscript::Empty => {
                require_real_data!(
                    false,
                    &format!(
                        "the busiest real Cursor composer ({header_count} headers) has no renderable prose"
                    ),
                );
            }
            CursorChatTranscript::Unavailable => {
                panic!("busiest composer's record should be readable")
            }
        }
    }

    // --- B2: second Antigravity IDE store dedup --------------------------------

    #[test]
    fn antigravity_conversation_uuid_reads_pb_and_db_stems_only() {
        let pb = Path::new("C:\\Users\\me\\.gemini\\antigravity-ide\\conversations\\abc-123.pb");
        assert_eq!(
            antigravity_conversation_uuid(pb).as_deref(),
            Some("abc-123")
        );
        let db = Path::new("C:\\Users\\me\\.gemini\\antigravity\\conversations\\DEF-456.db");
        assert_eq!(
            antigravity_conversation_uuid(db).as_deref(),
            Some("def-456")
        );
        // Not in a conversations dir -> None.
        let brain = Path::new("C:\\Users\\me\\.gemini\\antigravity-ide\\brain\\x\\t.pb");
        assert_eq!(antigravity_conversation_uuid(brain), None);
        // Wrong extension -> None.
        let other = Path::new("C:\\Users\\me\\.gemini\\antigravity-ide\\conversations\\notes.txt");
        assert_eq!(antigravity_conversation_uuid(other), None);
    }

    #[test]
    fn antigravity_ide_conversation_file_predicate_is_kind_gated() {
        let ide = Path::new("C:\\Users\\me\\.gemini\\antigravity-ide\\conversations\\u.pb");
        assert!(is_antigravity_ide_conversation_file(
            ide,
            "gemini_antigravity_ide_conversations"
        ));
        // The MAIN store's file must never trigger the IDE dedup, even by path.
        let main = Path::new("C:\\Users\\me\\.gemini\\antigravity\\conversations\\u.pb");
        assert!(!is_antigravity_ide_conversation_file(
            main,
            "gemini_antigravity_conversations"
        ));
        // IDE path but wrong (main) kind: not an IDE dedup candidate.
        assert!(!is_antigravity_ide_conversation_file(
            ide,
            "gemini_antigravity_conversations"
        ));
    }

    #[test]
    fn antigravity_ide_conversation_overlapping_main_uuid_is_deduped() {
        // The dedup drops an IDE conversation whose UUID also exists in the main store
        // (same chat, second store) and keeps an IDE-unique one. Build a synthetic main
        // store on disk, read its UUID set the same way production does (via the
        // injectable dir seam), then assert the pure membership rule that
        // `scan_metadata_file` applies.
        let base = tempdir_projectlike();
        let home = base.path();
        let main_convos = antigravity_main_conversations_dir_in(Some(home)).unwrap();
        fs::create_dir_all(&main_convos).unwrap();

        let shared_uuid = "11111111-1111-4111-8111-111111111111";
        let unique_uuid = "22222222-2222-4222-8222-222222222222";
        // Main store holds the shared conversation (and a WAL sidecar that must be
        // ignored — only `.pb`/`.db` stems are UUIDs).
        fs::write(main_convos.join(format!("{shared_uuid}.pb")), b"main").unwrap();
        fs::write(main_convos.join(format!("{shared_uuid}.pb-wal")), b"wal").unwrap();

        let main_uuids = antigravity_conversation_uuids_in_dir(Some(&main_convos));
        assert_eq!(main_uuids.len(), 1, "WAL sidecar is not a conversation");

        let ide_convos = home
            .join(".gemini")
            .join("antigravity-ide")
            .join("conversations");
        let ide_shared = ide_convos.join(format!("{shared_uuid}.pb"));
        let ide_unique = ide_convos.join(format!("{unique_uuid}.pb"));

        // Overlapping IDE conversation -> deduped; unique one -> kept.
        assert!(
            antigravity_conversation_uuid_in_set(&ide_shared, &main_uuids),
            "IDE conversation overlapping the main store is deduped away"
        );
        assert!(
            !antigravity_conversation_uuid_in_set(&ide_unique, &main_uuids),
            "IDE-unique conversation survives the dedup"
        );
        // An empty main set (main store absent) makes the dedup a no-op: nothing hidden.
        let empty = antigravity_conversation_uuids_in_dir(None);
        assert!(!antigravity_conversation_uuid_in_set(&ide_shared, &empty));
    }

    #[test]
    fn antigravity_proto_map_for_picks_store_by_path() {
        // The proto map chosen for a conversation must come from that conversation's
        // OWN store, selected purely by whether the path is under `antigravity-ide/`.
        // (We assert the selection rule, not emptiness: a real dev machine may have a
        // proto in either store.) The lookups must also never panic.
        let ide = Path::new("C:\\Users\\me\\.gemini\\antigravity-ide\\conversations\\u.db");
        let main = Path::new("C:\\Users\\me\\.gemini\\antigravity\\conversations\\u.db");
        assert!(is_antigravity_ide_path(ide));
        assert!(!is_antigravity_ide_path(main));
        // Exercise both cache branches; the maps are Arc<BTreeMap>, contents depend on
        // the host, so we only require the calls to resolve without panicking.
        let _ide_map = antigravity_proto_map_for(ide);
        let _main_map = antigravity_proto_map_for(main);
    }

    #[test]
    fn nearest_project_root_prefers_closest_marker_ancestor() {
        let outer = tempfile::tempdir().unwrap();
        fs::write(outer.path().join("package.json"), "{}").unwrap();
        let nested = outer.path().join("packages").join("docs-app");
        let docs = nested.join("docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(nested.join("Cargo.toml"), "[package]\nname='docs-app'").unwrap();
        let target = docs.join("guide.md");
        fs::write(&target, "# Guide").unwrap();

        assert_eq!(nearest_project_root_for_path(&target), Some(nested));
    }

    #[test]
    fn nearest_project_root_returns_none_without_markers() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("notes.md");
        fs::write(&target, "# Notes").unwrap();

        assert_eq!(nearest_project_root_for_path(&target), None);
    }

    #[test]
    #[ignore = "depends on the local user's real ~/.gemini/antigravity-ide store"]
    fn real_antigravity_ide_unique_conversation_count() {
        // Drive the real IDE conversations source through the scanner and report how
        // many UNIQUE conversations survive the cross-store UUID dedup. Counts only.
        let source = discovery_sources().into_iter().find(|source| {
            source.kind == "gemini_antigravity_ide_conversations" && source.path.is_dir()
        });
        require_real_data!(
            source.is_some(),
            "an installed Antigravity IDE conversations source is unavailable",
        );
        let source = source.expect("Antigravity IDE source checked by require_real_data");
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        scan_text_metadata_source(&source, &mut candidates, &mut sessions);
        let sessions = finalize_sessions(sessions, &[]);
        require_real_data!(
            !sessions.is_empty(),
            "the real Antigravity IDE store produced no conversations",
        );
        println!(
            "[real] antigravity-ide UNIQUE conversations added (deduped vs main store): {}",
            sessions.len()
        );
        // The dedup must strictly reduce the store's file count (overlap exists).
        assert!(
            sessions.len() < 29,
            "most IDE conversations overlap the main store"
        );
    }
}

#[cfg(test)]
mod discovery_cancel_tests {
    use super::*;
    use std::cell::Cell;

    fn options() -> DiscoveryOptions {
        DiscoveryOptions {
            limit: 500,
            session_limit: 500,
            include_loose_sessions: true,
            include_agents: false,
            include_technical_candidates: false,
        }
    }

    fn folder_source(path: &Path, index: usize) -> DiscoverySource {
        DiscoverySource {
            kind: format!("test_folder_{index}"),
            label: format!("Test folder {index}"),
            path: path.to_path_buf(),
            detail: None,
            mode: SourceMode::KnownFolder,
        }
    }

    #[test]
    fn a_run_stopped_before_it_starts_reads_nothing_and_returns_no_report() {
        let cancel = DiscoveryCancel::new();
        cancel.cancel();
        let sources_read = Cell::new(false);
        let registry_read = Cell::new(false);
        let report = discover_known_projects_with(
            &[],
            options(),
            false,
            || {
                sources_read.set(true);
                Vec::new()
            },
            |_| registry_read.set(true),
            &cancel,
        );
        assert!(report.is_none());
        assert!(!sources_read.get());
        assert!(!registry_read.get());
    }

    #[test]
    fn stop_mid_run_ends_between_sources_and_drops_the_partial_report() {
        let folders: Vec<tempfile::TempDir> =
            (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
        let sources = || {
            folders
                .iter()
                .enumerate()
                .map(|(index, folder)| folder_source(folder.path(), index))
                .collect::<Vec<_>>()
        };

        // The scan itself stops inside the first source and never reaches the others.
        let cancel = DiscoveryCancel::tripping_after(1);
        let scope = DiscoveryCancelGuard::enter(&cancel);
        let mut candidates = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        let searched =
            scan_inventory_sources(sources(), &options(), false, &mut candidates, &mut sessions);
        assert_eq!(searched.len(), 1, "stopped after the first source");
        drop(scope);

        // The whole run: stopped part way, it returns no report and skips the registries.
        let registry_read = Cell::new(false);
        let report = discover_known_projects_with(
            &[],
            options(),
            false,
            sources,
            |_| registry_read.set(true),
            &DiscoveryCancel::tripping_after(1),
        );
        assert!(
            report.is_none(),
            "a stopped run never returns a half-read report"
        );
        assert!(
            !registry_read.get(),
            "the registries were not read after Stop"
        );
        assert!(!discovery_cancelled(), "the Stop does not outlive its run");

        // Without Stop, the same run reads every source and the registries.
        let registry_read = Cell::new(false);
        let report = discover_known_projects_with(
            &[],
            options(),
            false,
            sources,
            |_| registry_read.set(true),
            &DiscoveryCancel::new(),
        )
        .expect("an unstopped run returns its report");
        assert_eq!(report.searched_locations.len(), 3);
        assert!(registry_read.get());
    }

    /// 21 Nov: a Stop pressed while the found folders were being sized waited for every
    /// remaining estimate (~20 s for 400 folders). Each folder now checks Stop first.
    #[test]
    fn a_stop_during_sizing_skips_the_remaining_folders() {
        let folders: Vec<tempfile::TempDir> =
            (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
        let mut candidates: Vec<ProjectDiscoveryCandidate> = folders
            .iter()
            .map(|folder| {
                finalize_candidate(CandidateBuilder {
                    path: folder.path().to_path_buf(),
                    ..CandidateBuilder::default()
                })
            })
            .collect();
        let cancel = DiscoveryCancel::new();
        cancel.cancel();
        let _scope = DiscoveryCancelGuard::enter(&cancel);
        crate::tests::EXPENSIVE_PROBES.with(|log| log.borrow_mut().clear());
        add_candidate_estimates(&mut candidates);
        let probes = crate::tests::EXPENSIVE_PROBES.with(|log| log.borrow_mut().split_off(0));
        assert!(
            probes.iter().all(|probe| !probe.starts_with("estimate:")),
            "no folder is sized after Stop: {probes:?}"
        );
        assert!(candidates.iter().all(|c| c.estimated_files.is_none()));
    }

    #[test]
    fn stop_from_another_thread_is_seen_by_the_running_scan() {
        let cancel = DiscoveryCancel::new();
        let remote = cancel.clone();
        std::thread::spawn(move || remote.cancel()).join().unwrap();
        let _scope = DiscoveryCancelGuard::enter(&cancel);
        assert!(discovery_cancelled());
    }
}

#[cfg(test)]
mod on_disk_spelling_tests {
    use super::on_disk_spelling;

    /// A known folder written in code as "projects" takes its real spelling on disk, so a
    /// project found inside it isn't added as `…\projects\…` when the folder is `Projects`.
    #[test]
    fn a_known_folder_takes_its_spelling_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Projects")).unwrap();
        let resolved = on_disk_spelling(dir.path().join("projects"));
        assert_eq!(resolved.file_name().unwrap(), "Projects");
        assert_eq!(resolved.parent().unwrap(), dir.path());
        // A part that isn't there keeps its spelling.
        let missing = on_disk_spelling(dir.path().join("dev"));
        assert_eq!(missing.file_name().unwrap(), "dev");
        // Not a local drive path: unchanged, nothing listed.
        let share = std::path::PathBuf::from(r"\wsl.localhost\Ubuntu\home\me\projects");
        assert_eq!(on_disk_spelling(share.clone()), share);
    }
}
