//! The deep levels of Search inside files: AI conversations, and "Search
//! everything" (every file of the projects searched, every conversation and
//! the databases among them). Nothing is indexed: files are read live, a few
//! at a time, in the background, and the person can stop at any moment. It can
//! take hours on a large catalog, so the screen says so first.
//!
//! Read-only throughout: files are opened without recalling online-only
//! files, SQLite databases are opened immutable (no locks, no journal or WAL
//! files created, nothing recovered), and nothing is written. Private and
//! protected files are never read at any level, and neither is Code Hangar's
//! own data folder. Every snippet is masked like the conversation view does,
//! on the whole line, before it is cut.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::AppState;

const MAX_HITS: usize = 2_000;
const MAX_HITS_PER_DATABASE: usize = 5;
const SNIPPET_BEFORE: usize = 60;
const SNIPPET_AFTER: usize = 120;
/// A line longer than this is read in pieces (minified files, huge JSON lines).
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
const RAW_CHUNK_BYTES: usize = 4 * 1024 * 1024;
/// Around a raw-scan match, this much is decoded to check every word.
const RAW_CONTEXT_BYTES: usize = 4 * 1024;
const BINARY_PROBE_BYTES: usize = 8 * 1024;
/// One query on one column of one table may take this long before it is skipped.
const SQLITE_QUERY_BUDGET: Duration = Duration::from_secs(20);
/// Every AI conversation on the PC: far above any real count.
const ALL_SESSIONS: usize = 1_000_000;
/// Database files read as raw bytes when they aren't SQLite.
const DATABASE_EXTENSIONS: &[&str] = &[
    "db", "sqlite", "sqlite3", "db3", "vscdb", "ldb", "mdb", "accdb", "realm", "lmdb", "kdb",
];
/// Conversation files read line by line; anything else goes through the conversation view.
const PLAIN_SESSION_EXTENSIONS: &[&str] = &["jsonl", "json", "md", "txt", "log", "ndjson"];

/// What one result is.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSearchHit {
    /// Its number in this search, for Show in folder.
    pub id: u64,
    /// "conversation", "file" or "database".
    pub kind: String,
    pub project_id: Option<i64>,
    /// The file's place in Code Hangar's list, when it has one (opens in the app).
    pub node_id: Option<i64>,
    pub title: String,
    /// Shown under the title: the path in its project, or the app the conversation is from.
    pub path: String,
    /// A conversation's reference, as the conversation list knows it.
    pub session_path: Option<String>,
    pub snippet: String,
    /// A conversation read as a plain file: how far into it (bytes, up to the end
    /// of the matching line) the words are, so it opens with that part loaded.
    pub match_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSearchStatus {
    pub job_id: String,
    /// "running", "done", "stopped" or "failed".
    pub state: String,
    /// What it is doing now, in plain words.
    pub phase: String,
    pub files_read: u64,
    pub bytes_read: u64,
    pub skipped_files: u64,
    /// Generated folders left out (when they aren't included).
    pub generated_folders_skipped: u64,
    pub current: Option<String>,
    pub elapsed_ms: u64,
    pub hit_count: usize,
    /// The results from `from` on, so the screen only fetches what's new.
    pub hits: Vec<DeepSearchHit>,
    pub truncated: bool,
    pub message: Option<String>,
}

pub struct DeepSearchRequest {
    pub query: String,
    pub project_id: Option<i64>,
    /// Every file of the projects searched and their databases, not only conversations.
    pub everything: bool,
    /// Also read the folders tools generate (installed libraries, build output,
    /// caches): copies of text written elsewhere, so they're skipped by default.
    pub include_generated: bool,
}

#[derive(Default)]
struct FileFilters {
    path: String,
    name: String,
}

impl FileFilters {
    fn new(path: Option<&str>, name: Option<&str>) -> Self {
        Self {
            path: path
                .unwrap_or_default()
                .trim()
                .to_lowercase()
                .replace('\\', "/"),
            name: name.unwrap_or_default().trim().to_lowercase(),
        }
    }

    // Project paths are relative. Conversations live in external stores and
    // can also have a human-readable title distinct from the store's filename.
    fn matches(&self, path: &str, title: Option<&str>) -> bool {
        if !self.path.is_empty() && !path.to_lowercase().replace('\\', "/").contains(&self.path) {
            return false;
        }
        self.name.is_empty()
            || path
                .rsplit(['/', '\\'])
                .next()
                .is_some_and(|name| name.to_lowercase().contains(&self.name))
            || title.is_some_and(|title| title.to_lowercase().contains(&self.name))
    }
}

struct StoredHit {
    hit: DeepSearchHit,
    /// Where it is on disk, kept here: Show in folder never takes a path from the screen.
    on_disk: PathBuf,
}

struct Job {
    id: String,
    generation: u64,
    state: &'static str,
    phase: String,
    files_read: u64,
    bytes_read: u64,
    skipped_files: u64,
    generated_folders_skipped: u64,
    current: Option<String>,
    started: Instant,
    finished: Option<Duration>,
    hits: Vec<StoredHit>,
    truncated: bool,
    message: Option<String>,
}

/// The one deep search. Its generation only changes while this lock is held,
/// so a Stop and a start can't cross.
static JOB: Mutex<Option<Job>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn job() -> std::sync::MutexGuard<'static, Option<Job>> {
    JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Generation 0 is never stopped: tests read files outside any search.
fn stopped(generation: u64) -> bool {
    generation != 0 && GENERATION.load(Ordering::SeqCst) != generation
}

/// Update the job, only while it is still this search.
fn with_job(generation: u64, update: impl FnOnce(&mut Job)) {
    if let Some(job) = job().as_mut().filter(|job| job.generation == generation) {
        update(job);
    }
}

/// Stop the deep search `job_id`, if it is the one running. Nothing else
/// changes; its results so far stay.
pub fn deep_search_cancel(job_id: &str) {
    let mut guard = job();
    if let Some(job) = guard
        .as_mut()
        .filter(|job| job.id == job_id && job.state == "running")
    {
        GENERATION.fetch_add(1, Ordering::SeqCst);
        job.state = "stopped";
        job.finished = Some(job.started.elapsed());
        job.current = None;
        job.message = Some("You stopped the search. The results found so far stay.".to_string());
    }
}

/// Start a deep search on a background thread; a running one stops first.
pub fn deep_search_start(state: &AppState, request: DeepSearchRequest) -> Result<String, String> {
    deep_search_start_filtered(state, request, None, None)
}

pub fn deep_search_start_filtered(
    state: &AppState,
    request: DeepSearchRequest,
    path_filter: Option<&str>,
    name_filter: Option<&str>,
) -> Result<String, String> {
    let filters = FileFilters::new(path_filter, name_filter);
    let terms = terms_for(&request.query);
    if request.query.trim().chars().count() < 2 || terms.is_empty() {
        return Err("Type at least two characters to search inside files.".to_string());
    }
    let (id, generation) = {
        let mut guard = job();
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("deep-{generation}");
        *guard = Some(Job {
            id: id.clone(),
            generation,
            state: "running",
            phase: "Starting".to_string(),
            files_read: 0,
            bytes_read: 0,
            skipped_files: 0,
            generated_folders_skipped: 0,
            current: None,
            started: Instant::now(),
            finished: None,
            hits: Vec::new(),
            truncated: false,
            message: None,
        });
        (id, generation)
    };
    let state = state.clone();
    std::thread::Builder::new()
        .name("deep-search".to_string())
        .spawn(move || {
            let outcome = run(&state, &request, &filters, &terms, generation);
            with_job(generation, |job| {
                if job.state == "running" {
                    job.finished = Some(job.started.elapsed());
                    job.current = None;
                    match outcome {
                        Ok(()) => {
                            job.state = "done";
                            job.phase = "Finished".to_string();
                        }
                        Err(message) => {
                            job.state = "failed";
                            job.message = Some(message);
                        }
                    }
                }
            });
        })
        .map_err(|error| format!("Code Hangar couldn't start the search: {error}"))?;
    Ok(id)
}

pub fn deep_search_status(job_id: &str, from: usize) -> Result<DeepSearchStatus, String> {
    let guard = job();
    let job = guard
        .as_ref()
        .filter(|job| job.id == job_id)
        .ok_or_else(|| "This search is over or was replaced by a newer one.".to_string())?;
    Ok(DeepSearchStatus {
        job_id: job.id.clone(),
        state: job.state.to_string(),
        phase: job.phase.clone(),
        files_read: job.files_read,
        bytes_read: job.bytes_read,
        skipped_files: job.skipped_files,
        generated_folders_skipped: job.generated_folders_skipped,
        current: job.current.clone(),
        elapsed_ms: job
            .finished
            .unwrap_or_else(|| job.started.elapsed())
            .as_millis() as u64,
        hit_count: job.hits.len(),
        hits: job
            .hits
            .iter()
            .skip(from)
            .map(|stored| stored.hit.clone())
            .collect(),
        truncated: job.truncated,
        message: job.message.clone(),
    })
}

/// Show one result in File Explorer. The place comes from the search's own
/// record of the result, never from the screen.
pub fn deep_search_reveal(job_id: &str, hit_id: u64) -> Result<(), String> {
    let path = {
        let guard = job();
        let job = guard
            .as_ref()
            .filter(|job| job.id == job_id)
            .ok_or_else(|| "This search is over or was replaced by a newer one.".to_string())?;
        job.hits
            .iter()
            .find(|stored| stored.hit.id == hit_id)
            .map(|stored| stored.on_disk.clone())
            .ok_or_else(|| "That result is no longer in this search.".to_string())?
    };
    crate::reveal_path_external(&path.to_string_lossy())
}

// ---------------------------------------------------------------- matching

/// The words a line must all contain (any case). A query in double quotes is one phrase.
fn terms_for(query: &str) -> Vec<String> {
    let trimmed = query.trim();
    if trimmed.contains('"') {
        let phrase = trimmed.replace('"', "").trim().to_lowercase();
        return if phrase.is_empty() {
            Vec::new()
        } else {
            vec![phrase]
        };
    }
    trimmed
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|term| !term.is_empty())
        .collect()
}

fn line_matches(lower: &str, terms: &[String]) -> bool {
    terms.iter().all(|term| lower.contains(term.as_str()))
}

/// A JSON string's escapes read back in one left-to-right pass: `\\`, `\"`,
/// `\/`, `\n`, `\r`, `\t`, `\b`, `\f` and `\uXXXX` (surrogate pairs joined).
/// Anything else is left as written, so a line that isn't JSON is unchanged
/// apart from those escapes. A chain of replaces can't do this: replacing
/// `\n` first turns `\\new` (a folder named `new`) into a line break.
fn json_unescape_lossy(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('/') => out.push('/'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.clone().skip(1).take(4).collect();
                let high = (hex.len() == 4 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                    .then(|| u16::from_str_radix(&hex, 16).ok())
                    .flatten();
                let Some(high) = high else {
                    out.push('\\');
                    continue;
                };
                // The `u` and its four digits.
                for _ in 0..5 {
                    chars.next();
                }
                // A high surrogate followed by `\uDC00..DFFF` makes one character.
                if (0xD800..0xDC00).contains(&high) {
                    let next: String = chars.clone().take(6).collect();
                    let low = next
                        .strip_prefix("\\u")
                        .and_then(|hex| u16::from_str_radix(hex, 16).ok())
                        .filter(|low| (0xDC00..0xE000).contains(low));
                    if let Some(low) = low {
                        for _ in 0..6 {
                            chars.next();
                        }
                        let code = 0x10000
                            + ((u32::from(high) - 0xD800) << 10)
                            + (u32::from(low) - 0xDC00);
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        continue;
                    }
                }
                out.push(char::from_u32(u32::from(high)).unwrap_or('\u{FFFD}'));
                continue;
            }
            _ => {
                out.push('\\');
                continue;
            }
        }
        chars.next();
    }
    out
}

/// The line holds every word, as written or with its JSON escapes read back
/// (a conversation file stores `C:\proj\src` as `C:\\proj\\src`).
fn line_text_matches(line: &str, terms: &[String]) -> bool {
    line_matches(&line.to_lowercase(), terms)
        || (line.contains('\\')
            && escapes_may_spell(line, terms)
            && line_matches(&json_unescape_lossy(line).to_lowercase(), terms))
}

/// Whether reading a line's escapes back could give it a word it doesn't hold as written.
/// Every escape reads back as one character, so only a word with such a character can appear
/// that way, or any word when the line writes characters as `\uXXXX`. Reading the escapes of
/// every line back is most of the time a search takes. (A Greek sigma's lower case depends on
/// the letters beside it, so a word with one is always looked for both ways.)
fn escapes_may_spell(line: &str, terms: &[String]) -> bool {
    let from_an_escape = |c: char| matches!(c, '\\' | '"' | '/' | 'σ' | 'ς') || c.is_control();
    terms.iter().any(|term| term.contains(from_an_escape)) || line.contains("\\u")
}

/// A short, readable piece of `line` around the first word. The whole line is
/// masked first, exactly like the conversation view masks it (keys, private
/// key blocks, connection strings), and only then cut, so a key name is never
/// cut off from its value. A line that carries Code Hangar's own connector
/// token gives no snippet at all. `None`: the masked line no longer holds
/// the words, so it isn't shown as a result.
fn snippet_around(line: &str, terms: &[String]) -> Option<String> {
    if hangar_protect::contains_codehangar_mcp_token_marker(line) {
        return None;
    }
    // A line of a JSON conversation store is read with its escapes read back
    // first (`C:\\proj` shows as `C:\proj`); any other line as written first
    // (`src\backend` in a README is not JSON). The other reading is a
    // second try, so a match in either spelling is never lost.
    if !line.contains('\\') {
        return snippet_of(line, terms);
    }
    let unescaped = json_unescape_lossy(line);
    let json_like = matches!(line.trim_start().as_bytes().first(), Some(b'{' | b'['));
    if json_like {
        snippet_of(&unescaped, terms).or_else(|| snippet_of(line, terms))
    } else {
        snippet_of(line, terms).or_else(|| snippet_of(&unescaped, terms))
    }
}

/// [`snippet_around`] for one spelling of the line.
fn snippet_of(text: &str, terms: &[String]) -> Option<String> {
    let (masked, _) = crate::redact_secrets(text);
    let chars: Vec<char> = masked
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // Find the first word by characters, so a letter that changes length when
    // lowercased can't shift the window: the original text is always shown.
    let first = terms.first()?;
    let lower_chars: Vec<String> = chars.iter().map(|c| c.to_lowercase().collect()).collect();
    let mut lower = String::new();
    let mut starts = Vec::with_capacity(chars.len());
    for piece in &lower_chars {
        starts.push(lower.len());
        lower.push_str(piece);
    }
    if !line_matches(&lower, terms) {
        return None;
    }
    let at_byte = lower.find(first.as_str())?;
    let index = starts.partition_point(|start| *start < at_byte);
    let start = index.saturating_sub(SNIPPET_BEFORE);
    let end = (index + SNIPPET_AFTER).min(chars.len());
    let text = chars[start..end]
        .iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "{}{text}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" }
    ))
}

// ------------------------------------------------------------------ the run

fn run(
    state: &AppState,
    request: &DeepSearchRequest,
    filters: &FileFilters,
    terms: &[String],
    generation: u64,
) -> Result<(), String> {
    let own_data = state
        .db_path()
        .parent()
        .map(|folder| folder.to_string_lossy().to_lowercase().replace('/', "\\"));
    search_conversations(state, request, filters, terms, generation)?;
    if request.everything && !stopped(generation) {
        search_project_files(
            state,
            request,
            filters,
            terms,
            generation,
            own_data.as_deref(),
        )?;
    }
    Ok(())
}

/// Add a result; false once the search is stopped or holds as many as it shows.
fn push_hit(generation: u64, mut hit: DeepSearchHit, on_disk: PathBuf) -> bool {
    let mut keep_going = false;
    with_job(generation, |job| {
        if job.state != "running" {
            return;
        }
        if job.hits.len() >= MAX_HITS {
            job.truncated = true;
            return;
        }
        hit.id = job.hits.len() as u64 + 1;
        job.hits.push(StoredHit { hit, on_disk });
        keep_going = true;
    });
    keep_going
}

fn read_progress(generation: u64, bytes: u64) {
    with_job(generation, |job| {
        job.files_read += 1;
        job.bytes_read += bytes;
    });
}

fn skipped(generation: u64) {
    with_job(generation, |job| job.skipped_files += 1);
}

/// Runs `work` while a watcher calls `on_stop` as soon as the search is stopped.
fn with_stop_watcher<T>(
    generation: u64,
    on_stop: impl Fn() + Send + 'static,
    work: impl FnOnce() -> T,
) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let done = done.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                if stopped(generation) {
                    on_stop();
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        })
    };
    let result = work();
    done.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    result
}

// ------------------------------------------------------------ conversations

fn search_conversations(
    state: &AppState,
    request: &DeepSearchRequest,
    filters: &FileFilters,
    terms: &[String],
    generation: u64,
) -> Result<(), String> {
    with_job(generation, |job| {
        job.phase = "Finding your AI conversations".to_string()
    });
    crate::sync_wsl_scan_flag(state);
    let roots = crate::registered_roots_for_state(state)?;
    let cancel = hangar_discovery::DiscoveryCancel::new();
    let stop = cancel.clone();
    let report = with_stop_watcher(
        generation,
        move || stop.cancel(),
        || {
            hangar_discovery::discover_session_inventory_until_cancelled(
                &roots,
                hangar_discovery::DiscoveryOptions {
                    limit: 1,
                    session_limit: ALL_SESSIONS,
                    include_loose_sessions: true,
                    include_agents: true,
                    include_technical_candidates: false,
                },
                &cancel,
            )
        },
    );
    let Some(report) = report else {
        return Ok(());
    };
    with_job(generation, |job| {
        job.phase = "Reading AI conversations".to_string()
    });
    read_conversations(&report.sessions, request, filters, terms, generation);
    Ok(())
}

/// Search several conversations at once. The results are shown in the list's order: each one
/// waits until every conversation before it was read.
fn read_conversations(
    sessions: &[hangar_core::SessionDiscoveryCandidate],
    request: &DeepSearchRequest,
    filters: &FileFilters,
    terms: &[String],
    generation: u64,
) {
    let next = AtomicUsize::new(0);
    let full = AtomicBool::new(false);
    let shown = Mutex::new((0usize, BTreeMap::new()));
    std::thread::scope(|scope| {
        for _ in 0..FILE_READERS.min(sessions.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::SeqCst);
                let Some(session) = sessions.get(index) else {
                    return;
                };
                if stopped(generation) || full.load(Ordering::SeqCst) {
                    return;
                }
                let found = search_conversation(session, request, filters, terms, generation);
                let mut shown = shown
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let (place, waiting) = &mut *shown;
                waiting.insert(index, found);
                while let Some(found) = waiting.remove(place) {
                    *place += 1;
                    if found.is_some_and(|(hit, file)| !push_hit(generation, hit, file)) {
                        full.store(true, Ordering::SeqCst);
                        return;
                    }
                }
            });
        }
    });
}

/// The result one conversation gives, and its file; `None` when it holds no match, is left out
/// or can't be read.
fn search_conversation(
    session: &hangar_core::SessionDiscoveryCandidate,
    request: &DeepSearchRequest,
    filters: &FileFilters,
    terms: &[String],
    generation: u64,
) -> Option<(DeepSearchHit, PathBuf)> {
    if let Some(project_id) = request.project_id {
        if !session.linked_registered_project_ids.contains(&project_id) {
            return None;
        }
    }
    let Ok((file, fragment)) = crate::resolve_allowed_session_file(&session.path) else {
        skipped(generation);
        return None;
    };
    let file_text = file.to_string_lossy();
    if !filters.matches(&file_text, Some(&session.display_name))
        || hangar_protect::is_sensitive_path(&file_text)
        || hangar_protect::is_strong_protected_path(&file_text)
    {
        return None;
    }
    with_job(generation, |job| {
        job.current = Some(session.display_name.clone());
    });
    let plain_extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            PLAIN_SESSION_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        });
    let mut found = None;
    let mut match_bytes = None;
    let mut read_plain = false;
    if fragment.is_none() && plain_extension {
        // A conversation file is read whole, however big, one line (one message) at a time.
        match open_text_file(&file) {
            Ok(Some(handle)) => {
                read_plain = true;
                match first_matching_line(handle, terms, generation) {
                    Ok((line, bytes)) => {
                        read_progress(generation, bytes);
                        if line.is_some() {
                            match_bytes = Some(bytes);
                        }
                        found = line.map(|(_, text)| text);
                    }
                    Err(_) => skipped(generation),
                }
            }
            Ok(None) => {}
            Err(_) => {
                skipped(generation);
                return None;
            }
        }
    }
    if !read_plain {
        // Conversations kept in a database or a binary file (Cursor, Hermes, OpenCode,
        // Antigravity…): read the whole readable conversation the way the conversation
        // view does; it refuses what it can't read as a conversation.
        match crate::session_preview_for_search(session.path.clone(), || stopped(generation))? {
            Ok(preview) if crate::session_preview_is_unread(&preview) => skipped(generation),
            Ok(preview) => {
                let text = preview.rendered_text.unwrap_or(preview.text);
                read_progress(generation, text.len() as u64);
                found = text
                    .lines()
                    .find(|line| {
                        line_matches(&line.to_lowercase(), terms)
                            && snippet_around(line, terms).is_some()
                    })
                    .map(str::to_string);
            }
            Err(_) => skipped(generation),
        }
    }
    let snippet = found.and_then(|line| snippet_around(&line, terms))?;
    let hit = DeepSearchHit {
        id: 0,
        kind: "conversation".to_string(),
        project_id: session.linked_registered_project_ids.first().copied(),
        node_id: None,
        title: session.display_name.clone(),
        path: session.session_kind.clone(),
        session_path: Some(session.path.clone()),
        snippet,
        match_bytes,
    };
    Some((hit, file))
}

// ----------------------------------------------------------- project files

fn search_project_files(
    state: &AppState,
    request: &DeepSearchRequest,
    filters: &FileFilters,
    terms: &[String],
    generation: u64,
    own_data: Option<&str>,
) -> Result<(), String> {
    let db = state.db()?;
    let projects = db.projects_list_lite().map_err(|error| error.to_string())?;
    // One thread walks the folders; several read the files it finds. Opening a
    // file costs far more than reading its first bytes on Windows, so files are
    // opened side by side.
    let (sender, receiver) = std::sync::mpsc::sync_channel::<FileToRead>(FILE_READERS * 64);
    let receiver = Mutex::new(receiver);
    let full = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..FILE_READERS {
            let (receiver, full, db) = (&receiver, &full, db.clone());
            scope.spawn(move || loop {
                let next = receiver
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .recv();
                let Ok(file) = next else {
                    return;
                };
                // After a Stop, or once the results are full, the queue is only emptied.
                if stopped(generation) || full.load(Ordering::SeqCst) {
                    continue;
                }
                if !read_project_file(&db, &file, terms, generation) {
                    full.store(true, Ordering::SeqCst);
                }
            });
        }
        walk_projects(
            projects, request, filters, generation, own_data, &sender, &full,
        );
        drop(sender);
    });
    Ok(())
}

/// How many files, or conversations, are read at the same time.
const FILE_READERS: usize = 8;

/// Kinds of file that hold no text worth searching (images, media, archives,
/// compiled code, fonts, models): skipped without being opened.
const NO_TEXT_EXTENSIONS: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "bmp",
    "ico",
    "icns",
    "tif",
    "tiff",
    "ppm",
    "psd",
    "heic",
    "avif",
    "mp3",
    "mp4",
    "m4a",
    "m4v",
    "mkv",
    "mov",
    "avi",
    "webm",
    "wav",
    "flac",
    "ogg",
    "opus",
    "zip",
    "7z",
    "rar",
    "gz",
    "tgz",
    "xz",
    "bz2",
    "zst",
    "jar",
    "war",
    "apk",
    "aab",
    "ipa",
    "iso",
    "msi",
    "cab",
    "exe",
    "dll",
    "so",
    "dylib",
    "o",
    "obj",
    "a",
    "lib",
    "rlib",
    "rmeta",
    "pdb",
    "ilk",
    "exp",
    "pch",
    "pyc",
    "pyd",
    "pyo",
    "class",
    "dex",
    "wasm",
    "node",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "eot",
    "onnx",
    "safetensors",
    "gguf",
    "ggml",
    "pt",
    "pth",
    "ckpt",
    "npy",
    "npz",
    "parquet",
    "h5",
    "tflite",
];

struct FileToRead {
    project_id: i64,
    path: PathBuf,
    relative: String,
    title: String,
}

/// Walk every project searched and hand each file that may hold text to the readers.
fn walk_projects(
    projects: Vec<hangar_core::ProjectSummary>,
    request: &DeepSearchRequest,
    filters: &FileFilters,
    generation: u64,
    own_data: Option<&str>,
    sender: &std::sync::mpsc::SyncSender<FileToRead>,
    full: &AtomicBool,
) {
    let finished = || stopped(generation) || full.load(Ordering::SeqCst);
    for project in projects {
        if finished() {
            return;
        }
        if project.source == "fixture" || project.path.starts_with("fixture://") {
            continue;
        }
        if request.project_id.is_some_and(|id| id != project.id) {
            continue;
        }
        with_job(generation, |job| {
            job.phase = format!("Reading every file in {}", project.name);
        });
        let root = PathBuf::from(&project.path);
        let mut folders = vec![root.clone()];
        while let Some(folder) = folders.pop() {
            if finished() {
                return;
            }
            let Ok(entries) = std::fs::read_dir(&folder) else {
                skipped(generation);
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                if finished() {
                    return;
                }
                let path = entry.path();
                let absolute = path.to_string_lossy();
                // Windows paths compare without regard to case.
                if own_data.is_some_and(|own| {
                    let candidate = absolute.to_lowercase().replace('/', "\\");
                    candidate == own || candidate.starts_with(&format!("{own}\\"))
                }) {
                    continue;
                }
                let relative = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if hangar_protect::is_sensitive_path(&relative)
                    || hangar_protect::protected_level_for_path(&relative).is_some()
                    || hangar_protect::is_strong_protected_path(&relative)
                    || hangar_protect::is_strong_protected_path(&absolute)
                {
                    continue;
                }
                // The folder listing already carries this; on Windows it costs no extra call.
                let Ok(metadata) = entry.metadata() else {
                    skipped(generation);
                    continue;
                };
                // Links and junctions are never followed: they may lead outside the project.
                if metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
                    continue;
                }
                if metadata.is_dir() {
                    if !request.include_generated
                        && (is_generated_folder(&entry.file_name()) || is_git_worktree_copy(&path))
                    {
                        with_job(generation, |job| job.generated_folders_skipped += 1);
                    } else {
                        folders.push(path);
                    }
                    continue;
                }
                if !metadata.is_file() || has_no_text(&path) || !filters.matches(&relative, None) {
                    continue;
                }
                let file = FileToRead {
                    project_id: project.id,
                    title: entry.file_name().to_string_lossy().into_owned(),
                    path,
                    relative,
                };
                if sender.send(file).is_err() {
                    return;
                }
            }
        }
    }
}

/// Folders that tools fill by themselves: installed libraries, build output,
/// caches and Git's own store. What's in them is a copy of something written
/// elsewhere (or compressed), so a search through them mostly finds repeats.
const GENERATED_FOLDERS: &[&str] = &[
    "node_modules",
    "bower_components",
    ".pnpm",
    ".venv",
    "venv",
    "site-packages",
    "dist-packages",
    "__pycache__",
    "target",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".vite",
    ".parcel-cache",
    ".cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    ".gradle",
    ".git",
    "coverage",
];

/// Another working copy of a Git project (`git worktree add`, AI tools'
/// worktrees): its `.git` is a file pointing at the real repository, not a
/// folder. Searching it finds the project's own text again.
///
/// A Git submodule's `.git` is a file too (`gitdir: ../.git/modules/<name>`),
/// but its files are its own source, not a copy: only a `.git` file that
/// points into a repository's `worktrees` folder counts. At most 512
/// bytes are read, never through a link.
fn is_git_worktree_copy(folder: &Path) -> bool {
    use std::io::Read as _;
    let marker = folder.join(".git");
    if !std::fs::symlink_metadata(&marker).is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let Ok(file) = std::fs::File::open(&marker) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(512).read_to_end(&mut head).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    let Some(target) = text.trim_start().strip_prefix("gitdir:") else {
        return false;
    };
    let target = target
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .replace('\\', "/")
        .to_ascii_lowercase();
    target.contains("/worktrees/")
}

fn is_generated_folder(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    GENERATED_FOLDERS.contains(&name.as_str())
}

/// An image, a video, an archive, compiled code… by its extension. A database
/// is never skipped here, whatever it is called.
fn has_no_text(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|extension| NO_TEXT_EXTENSIONS.contains(&extension.as_str()))
}

/// Read one file and keep what it holds; false once no more results fit.
fn read_project_file(
    db: &hangar_db::Db,
    file: &FileToRead,
    terms: &[String],
    generation: u64,
) -> bool {
    with_job(generation, |job| job.current = Some(file.relative.clone()));
    let (found, bytes) = search_one_file(&file.path, terms, generation);
    read_progress(generation, bytes);
    if found.is_empty() {
        return true;
    }
    // Only a text file opens in the reader; a database is shown in File Explorer.
    let node_id = if found.iter().all(|(kind, _)| *kind == "file") {
        db.node_for_project_relative_path(file.project_id, &file.relative)
            .ok()
            .flatten()
    } else {
        None
    };
    for (kind, snippet) in found {
        let hit = DeepSearchHit {
            id: 0,
            kind: kind.to_string(),
            project_id: Some(file.project_id),
            node_id,
            title: file.title.clone(),
            path: file.relative.clone(),
            session_path: None,
            snippet,
            match_bytes: None,
        };
        if !push_hit(generation, hit, file.path.clone()) {
            return false;
        }
    }
    true
}

#[cfg(windows)]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// What the first bytes of a file say it is.
enum Probe {
    Sqlite,
    /// Not text: how many bytes were looked at to tell.
    Binary(usize),
    /// Text, with the open handle back at the start.
    Text(std::fs::File),
}

fn probe_file(path: &Path) -> std::io::Result<Probe> {
    let mut file = hangar_fs::open_local_file_no_recall(path)?;
    let mut head = vec![0u8; BINARY_PROBE_BYTES];
    let read = read_fully(&mut file, &mut head)?;
    head.truncate(read);
    if head.starts_with(b"SQLite format 3\0") {
        return Ok(Probe::Sqlite);
    }
    if head.contains(&0) {
        return Ok(Probe::Binary(read));
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Probe::Text(file))
}

/// A text file's handle (opened once), or `None` when it isn't text.
fn open_text_file(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    Ok(match probe_file(path)? {
        Probe::Text(file) => Some(file),
        _ => None,
    })
}

/// The results in one file: ("file", snippet) for a text file, ("database",
/// snippet) for each table that holds the words. Binary files that aren't
/// databases have no text and give none. Also the bytes really read, so the
/// screen never counts a file it only glanced at as read in full.
fn search_one_file(
    path: &Path,
    terms: &[String],
    generation: u64,
) -> (Vec<(&'static str, String)>, u64) {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let database_by_name = DATABASE_EXTENSIONS.contains(&extension.as_str());
    let probe = match probe_file(path) {
        Ok(probe) => probe,
        Err(_) => {
            skipped(generation);
            return (Vec::new(), 0);
        }
    };
    let as_database = |found: Vec<String>| -> Vec<(&'static str, String)> {
        found
            .into_iter()
            .map(|snippet| ("database", snippet))
            .collect()
    };
    match probe {
        Probe::Sqlite => match search_sqlite(path, terms, generation) {
            // SQLite reads what the queries need; the file's size is the honest upper bound.
            Some(found) => (
                as_database(found),
                std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
            ),
            None => {
                let (found, bytes) = search_raw_bytes(path, terms, generation);
                (as_database(found.into_iter().collect()), bytes)
            }
        },
        _ if database_by_name => {
            let (found, bytes) = search_raw_bytes(path, terms, generation);
            (as_database(found.into_iter().collect()), bytes)
        }
        // Not text (an image, a model, an archive…).
        Probe::Binary(looked_at) => (Vec::new(), looked_at as u64),
        Probe::Text(file) => match first_matching_line(file, terms, generation) {
            Ok((Some((number, line)), bytes)) => (
                snippet_around(&line, terms)
                    .map(|snippet| vec![("file", format!("Line {number}: {snippet}"))])
                    .unwrap_or_default(),
                bytes,
            ),
            Ok((None, bytes)) => (Vec::new(), bytes),
            Err(_) => (Vec::new(), 0),
        },
    }
}

fn read_fully(file: &mut std::fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        let read = file.read(&mut buffer[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    Ok(filled)
}

/// The first line holding every word, with its number, and the bytes read.
/// A very long line is read in pieces; a piece is numbered with its line.
fn first_matching_line(
    file: std::fs::File,
    terms: &[String],
    generation: u64,
) -> std::io::Result<(Option<(u64, String)>, u64)> {
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut buffer = Vec::new();
    let mut completed_lines = 0u64;
    let mut bytes = 0u64;
    loop {
        if stopped(generation) {
            return Ok((None, bytes));
        }
        buffer.clear();
        let read = (&mut reader)
            .take(MAX_LINE_BYTES as u64)
            .read_until(b'\n', &mut buffer)?;
        if read == 0 {
            return Ok((None, bytes));
        }
        bytes += read as u64;
        let line_number = completed_lines + 1;
        if buffer.last() == Some(&b'\n') {
            completed_lines += 1;
        }
        let line = String::from_utf8_lossy(&buffer);
        // A line whose words are found only inside a key (masked in the
        // snippet) doesn't end the search: a later line may hold them plainly.
        if line_text_matches(&line, terms) && snippet_around(line.trim_end(), terms).is_some() {
            return Ok((Some((line_number, line.trim_end().to_string())), bytes));
        }
    }
}

/// `path` as an SQLite URI that opens it immutable: read-only, no locks, no
/// journal or WAL files created, nothing recovered or checkpointed.
fn immutable_sqlite_uri(path: &Path) -> String {
    let mut encoded = String::new();
    for byte in path.to_string_lossy().replace('\\', "/").bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    let prefix = if encoded.starts_with('/') { "" } else { "/" };
    format!("file://{prefix}{encoded}?immutable=1")
}

/// A SQLite database: every text column of every table. `None` when it can't
/// be read as one (encrypted, damaged); its bytes are then searched instead.
fn search_sqlite(path: &Path, terms: &[String], generation: u64) -> Option<Vec<String>> {
    use rusqlite::{Connection, OpenFlags};

    // Hold the file open first, so an online-only file is never recalled.
    let guard = hangar_fs::open_local_file_no_recall(path).ok()?;
    let conn = Connection::open_with_flags(
        immutable_sqlite_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    // Somebody else's file: nothing in its own schema may call a function with side effects.
    conn.pragma_update(None, "trusted_schema", false).ok()?;
    let interrupt = Arc::new(conn.get_interrupt_handle());
    let query_started = Arc::new(Mutex::new(Instant::now()));
    let result = {
        let interrupt = interrupt.clone();
        let query_started_watch = query_started.clone();
        let done = Arc::new(AtomicBool::new(false));
        let done_watch = done.clone();
        // Interrupt a query when the person stops, or when one query runs too long.
        let watcher = std::thread::spawn(move || {
            while !done_watch.load(Ordering::SeqCst) {
                let too_long = query_started_watch
                    .lock()
                    .map(|started| started.elapsed() > SQLITE_QUERY_BUDGET)
                    .unwrap_or(false);
                if stopped(generation) || too_long {
                    interrupt.interrupt();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        let result = sqlite_matches(&conn, terms, generation, &query_started);
        done.store(true, Ordering::SeqCst);
        let _ = watcher.join();
        result
    };
    drop(conn);
    drop(guard);
    result.ok()
}

fn sqlite_matches(
    conn: &rusqlite::Connection,
    terms: &[String],
    generation: u64,
    query_started: &Mutex<Instant>,
) -> rusqlite::Result<Vec<String>> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut found = Vec::new();
    'tables: for table in tables {
        let quoted_table = format!("\"{}\"", table.replace('"', "\"\""));
        // Only columns that can hold text: declared TEXT/CHAR/CLOB/JSON, BLOB, or no type.
        let columns: Vec<String> = match conn.prepare(&format!("PRAGMA table_info({quoted_table})"))
        {
            Ok(mut stmt) => stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?))
                })?
                .filter_map(Result::ok)
                .filter(|(_, declared)| {
                    let declared = declared.to_ascii_uppercase();
                    declared.is_empty()
                        || ["TEXT", "CHAR", "CLOB", "JSON", "BLOB", "STRING"]
                            .iter()
                            .any(|kind| declared.contains(kind))
                })
                .map(|(name, _)| name)
                .collect(),
            Err(_) => continue,
        };
        for column in columns {
            if stopped(generation) || found.len() >= MAX_HITS_PER_DATABASE {
                break 'tables;
            }
            let quoted_column = format!("\"{}\"", column.replace('"', "\"\""));
            let condition = (1..=terms.len())
                .map(|index| format!("instr(lower(CAST({quoted_column} AS TEXT)), ?{index}) > 0"))
                .collect::<Vec<_>>()
                .join(" AND ");
            let sql = format!(
                "SELECT CAST({quoted_column} AS TEXT) FROM {quoted_table} WHERE {condition} LIMIT 1"
            );
            if let Ok(mut started) = query_started.lock() {
                *started = Instant::now();
            }
            let Ok(mut stmt) = conn.prepare(&sql) else {
                continue;
            };
            let value: Option<String> = stmt
                .query_row(rusqlite::params_from_iter(terms.iter()), |row| {
                    row.get::<_, Option<String>>(0)
                })
                .ok()
                .flatten();
            if let Some(snippet) = value
                .as_deref()
                .and_then(|value| snippet_around(value, terms))
            {
                found.push(format!("Table {table}, column {column}: {snippet}"));
            }
        }
    }
    Ok(found)
}

/// Any other database: its bytes, read in pieces, for the first word as UTF-8
/// or UTF-16 text (any case for plain letters), with every word checked in the
/// text around it. Compressed text isn't found. Also the bytes read.
fn search_raw_bytes(path: &Path, terms: &[String], generation: u64) -> (Option<String>, u64) {
    let mut bytes = 0u64;
    let found = raw_bytes_match(path, terms, generation, &mut bytes);
    (found, bytes)
}

fn raw_bytes_match(
    path: &Path,
    terms: &[String],
    generation: u64,
    bytes: &mut u64,
) -> Option<String> {
    let first = terms.first()?;
    let utf8 = first.as_bytes().to_vec();
    let utf16: Vec<u8> = first
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let mut file = hangar_fs::open_local_file_no_recall(path).ok()?;
    let overlap = utf16.len().max(utf8.len()) + RAW_CONTEXT_BYTES * 2;
    let mut window: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; RAW_CHUNK_BYTES];
    loop {
        if stopped(generation) {
            return None;
        }
        let read = read_fully(&mut file, &mut chunk).ok()?;
        *bytes += read as u64;
        window.extend_from_slice(&chunk[..read]);
        let lower = window.to_ascii_lowercase();
        for (needle, wide) in [(&utf8, false), (&utf16, true)] {
            let mut from = 0;
            while let Some(offset) = find_bytes(&lower[from..], needle) {
                let at = from + offset;
                from = at + 1;
                let mut start = at.saturating_sub(RAW_CONTEXT_BYTES);
                if wide && (at - start) % 2 == 1 {
                    start += 1;
                }
                let end = (at + RAW_CONTEXT_BYTES).min(window.len());
                let piece = &window[start..end];
                let text = if wide {
                    let units: Vec<u16> = piece
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(piece).into_owned()
                };
                let text: String = text
                    .chars()
                    .map(|c| {
                        if c.is_control() || c == '\u{fffd}' {
                            ' '
                        } else {
                            c
                        }
                    })
                    .collect();
                if let Some(snippet) = snippet_around(&text, terms) {
                    return Some(snippet);
                }
            }
        }
        if read < RAW_CHUNK_BYTES {
            return None;
        }
        let keep = window.len().saturating_sub(overlap);
        window.drain(..keep);
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(query: &str) -> Vec<String> {
        terms_for(query)
    }

    /// The tests that use the one shared job take turns.
    static JOB_TESTS: Mutex<()> = Mutex::new(());

    fn fresh_job(generation: u64) {
        *job() = Some(Job {
            id: format!("deep-test-{generation}"),
            generation,
            state: "running",
            phase: "Reading".to_string(),
            files_read: 0,
            bytes_read: 0,
            skipped_files: 0,
            generated_folders_skipped: 0,
            current: None,
            started: Instant::now(),
            finished: None,
            hits: Vec::new(),
            truncated: false,
            message: None,
        });
    }

    /// A conversation line stores `C:\proj\tests\new.ts` as JSON
    /// (`C:\\proj\\tests\\new.ts`); searching the Windows path finds it, and
    /// the snippet shows it as written, including folders starting with
    /// `n`, `t` or `r`.
    #[test]
    fn a_windows_path_in_plain_text_is_found_as_written() {
        // `\b`, `\f`, `\u` in a README are not JSON escapes.
        let terms = vec!["backend".to_string()];
        let line = r"See src\backend\api.ts for the routes.";
        assert!(line_text_matches(line, &terms));
        let snippet = snippet_around(line, &terms).expect("a plain-text match keeps its snippet");
        assert!(snippet.contains(r"src\backend\api.ts"), "{snippet}");
        let terms = vec!["features".to_string()];
        let line = r"C:\app\features\fixtures\unicode.md";
        let snippet = snippet_around(line, &terms).expect("found as written");
        assert!(snippet.contains(r"app\features\fixtures"), "{snippet}");
        // A JSON line still reads its escapes back.
        let terms = vec!["backend".to_string()];
        let json =
            serde_json::to_string(&serde_json::json!({"text": r"src\backend\api.ts"})).unwrap();
        let snippet = snippet_around(&json, &terms).expect("found in JSON");
        assert!(snippet.contains(r"src\backend\api.ts"), "{snippet}");
        assert!(!snippet.contains(r"src\\backend"), "{snippet}");
    }

    /// Leaving out the second reading of a line's escapes never changes the answer.
    #[test]
    fn escapes_are_read_back_whenever_they_could_make_a_match() {
        let lines = [
            r#"{"text":"C:\\proj\\tests\\new.ts"}"#,
            r#"{"text":"one\ntwo\tthree \"four\" five\/six"}"#,
            r#"{"text":"caf\u00e9 \u0066our mar\u006dalade"}"#,
            r#"{"text":"ΣΑΣ\tΣ ΟΔΟΣ\"Σ\tΑΣ"}"#,
            r#"{"text":"a\\nb a\nb \x \"}"#,
            "plain words, no escapes: four five/six",
        ];
        let words = [
            r"proj\tests",
            r"proj\\tests",
            "new",
            "nnew",
            "ests",
            "two",
            "ntwo",
            "\"four\"",
            "four",
            "five/six",
            "café",
            "marmalade",
            "σας",
            "σ οδος",
            "σ",
            "ς",
            "nb",
            "a\nb",
            "a",
            "x",
            "\\",
            "\\\\",
            "u00e9",
            "four five",
        ];
        for line in lines {
            for first in words {
                for second in words {
                    let terms = [first, second].map(str::to_lowercase);
                    let both_readings = line_matches(&line.to_lowercase(), &terms)
                        || line_matches(&json_unescape_lossy(line).to_lowercase(), &terms);
                    assert_eq!(
                        line_text_matches(line, &terms),
                        both_readings,
                        "{line} {terms:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_windows_path_is_found_in_a_json_conversation_line() {
        let line = serde_json::to_string(&serde_json::json!({
            "type": "tool_use",
            "input": { "file_path": r"C:\proj\tests\new.ts", "other": r"D:\x\node_modules\rimraf" }
        }))
        .unwrap();
        assert!(line.contains(r"C:\\proj\\tests\\new.ts"), "{line}");
        for query in [
            r"proj\tests\new.ts",
            r"src\app.ts x",
            r"x\node_modules\rimraf",
        ] {
            let words = terms(query);
            let expected = !query.contains("src");
            assert_eq!(line_text_matches(&line, &words), expected, "{query}");
        }
        let snippet = snippet_around(&line, &terms(r"proj\tests\new.ts")).unwrap();
        assert!(snippet.contains(r"C:\proj\tests\new.ts"), "{snippet}");
        assert!(snippet.contains(r"x\node_modules\rimraf"), "{snippet}");

        assert_eq!(
            json_unescape_lossy(r#"a\"b\\c\/d\u00e9\ud83d\ude00\q"#),
            "a\"b\\c/dé😀\\q"
        );
        assert_eq!(json_unescape_lossy(r"bad \u12 end\"), r"bad \u12 end\");
    }

    /// A line whose words are found only inside a key (masked in the
    /// snippet) doesn't hide the conversation: a later plain line is the hit.
    #[test]
    fn a_masked_first_match_does_not_drop_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("session.jsonl");
        let key_line = serde_json::to_string(&serde_json::json!({
            "text": "OPENAI_API_KEY=sk-proj-zebrafishAbCdEfGhIjKlMnOpQrStUv"
        }))
        .unwrap();
        let plain = serde_json::to_string(&serde_json::json!({
            "text": r"the zebrafish notes are in C:\work\notes.md"
        }))
        .unwrap();
        std::fs::write(&path, format!("{key_line}\n{{}}\n{{}}\n{{}}\n{plain}\n")).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let (found, _) = first_matching_line(file, &terms("zebrafish"), 0).unwrap();
        let (number, line) = found.expect("the plain line is found");
        assert_eq!(number, 5);
        let snippet = snippet_around(&line, &terms("zebrafish")).unwrap();
        assert!(snippet.contains(r"C:\work\notes.md"), "{snippet}");
    }

    #[test]
    fn a_line_matches_only_with_every_word_and_the_snippet_is_readable() {
        let words = terms("recycle bin");
        assert!(line_matches("open the recycle bin settings", &words));
        assert!(!line_matches("open the recycle settings", &words));
        let line = r#"{"type":"user","text":"Where is the Recycle Bin?\nAnd its size"}"#;
        let snippet = snippet_around(line, &words).unwrap();
        assert!(
            snippet.contains("Where is the Recycle Bin? And its size"),
            "{snippet}"
        );
    }

    #[test]
    fn snippets_are_masked_on_the_whole_line_before_they_are_cut() {
        // The key name is far before the word: masking the cut window alone missed it.
        let line = format!(
            r#""password": "Hx7pQ2mZ9vLk4", "note": "{} zebra""#,
            "x ".repeat(40)
        );
        let snippet = snippet_around(&line, &terms("zebra")).unwrap();
        assert!(!snippet.contains("Hx7pQ2mZ9vLk4"), "{snippet}");
        // A private key block and a connection string password, as the conversation view masks them.
        // Built at run time so the repository's own secret scan never sees a key-shaped literal.
        let marker = ["PRIVATE", "KEY"].join(" ");
        let pem = format!(
            "zebra -----BEGIN {marker}----- MIIEvQIBADANBgkqhkiG9w0BAQEFAASC+/abc== -----END {marker}-----"
        );
        let snippet = snippet_around(&pem, &terms("zebra")).unwrap();
        assert!(
            !snippet.contains("MIIEvQIBADANBgkqhkiG9w0BAQEFAASC"),
            "{snippet}"
        );
        let url = format!("zebra postgres://admin:{}@db.local/app", "S3cretPass99");
        let snippet = snippet_around(&url, &terms("zebra")).unwrap();
        assert!(!snippet.contains("S3cretPass99"), "{snippet}");
        // Code Hangar's own connector token: no snippet, so no result.
        assert_eq!(
            snippet_around("zebra CODEHANGAR_MCP_TOKEN=abc", &terms("zebra")),
            None
        );
        // A letter that changes length when lowercased doesn't swap in lowercase text.
        let snippet =
            snippet_around("İstanbul Zebra eyJhbGciOi.payload.sig", &terms("zebra")).unwrap();
        assert!(snippet.contains("Zebra"), "{snippet}");
    }

    #[test]
    fn reads_text_line_by_line_without_a_size_cap_and_skips_binary() {
        let temp = tempfile::tempdir().unwrap();
        let big = temp.path().join("big.log");
        let mut body = "filler line\n".repeat(200_000); // ~2.4 MB, over the docs/code cap
        body.push_str("the needle is here\n");
        std::fs::write(&big, body).unwrap();
        let (found, bytes) = search_one_file(&big, &terms("needle"), 0);
        assert_eq!(bytes, std::fs::metadata(&big).unwrap().len());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "file");
        assert!(found[0].1.starts_with("Line 200001: "), "{}", found[0].1);

        let binary = temp.path().join("image.bin");
        std::fs::write(&binary, [0u8, 1, 2, b'n', b'e', b'e', b'd', b'l', b'e', 0]).unwrap();
        assert_eq!(
            search_one_file(&binary, &terms("needle"), 0),
            (Vec::new(), 10)
        );
        // Known kinds without text aren't even opened.
        assert!(has_no_text(Path::new("photo.JPG")));
        assert!(has_no_text(Path::new("target/debug/app.exe")));
        assert!(!has_no_text(Path::new("chat.db")));
        assert!(!has_no_text(Path::new("notes.md")));
    }

    #[test]
    fn searches_inside_sqlite_without_writing_anything_and_raw_databases() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("chat.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            // WAL mode at rest: a read-only open could otherwise create -wal/-shm files.
            conn.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE messages(id INTEGER PRIMARY KEY, body TEXT, size INTEGER);
                 INSERT INTO messages(body, size) VALUES ('hello there', 1);
                 INSERT INTO messages(body, size) VALUES ('we talked about the Hangar launch', 2);
                 PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        }
        for sidecar in ["chat.db-wal", "chat.db-shm"] {
            let _ = std::fs::remove_file(temp.path().join(sidecar));
        }
        let before = std::fs::read(&db).unwrap();
        let (found, _) = search_one_file(&db, &terms("hangar launch"), 0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "database");
        assert!(
            found[0].1.starts_with("Table messages, column body: "),
            "{}",
            found[0].1
        );
        // Nothing written: the database is byte for byte the same, and no file appeared next to it.
        assert_eq!(std::fs::read(&db).unwrap(), before);
        let mut names: Vec<String> = std::fs::read_dir(temp.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["chat.db"]);

        // Not SQLite, but a database by its extension: UTF-16 text is found in the bytes,
        // and every word must be there.
        let raw = temp.path().join("store.ldb");
        let mut bytes = vec![0u8, 7, 9];
        bytes.extend(
            "note: Launch day"
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes()),
        );
        bytes.extend([0u8, 0]);
        std::fs::write(&raw, bytes).unwrap();
        let (found, _) = search_one_file(&raw, &terms("launch"), 0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.contains("Launch day"), "{}", found[0].1);
        assert!(search_one_file(&raw, &terms("launch rocket"), 0)
            .0
            .is_empty());
    }

    #[test]
    fn session_filters_match_the_store_path_and_either_filename_or_conversation_title() {
        let path = r"C:\Test Home\sessions\2026\ROLL_100%.jsonl";
        let title = Some("Notes de réunion");
        assert!(FileFilters::new(Some("sessions/2026"), Some(" RÉUNION ")).matches(path, title));
        assert!(FileFilters::new(None, Some("_100%")).matches(path, title));
        assert!(!FileFilters::new(Some("unrelated"), Some("roll")).matches(path, title));
        assert!(!FileFilters::new(None, Some("sessions")).matches(path, title));
        assert!(!FileFilters::new(None, Some("missing")).matches(path, title));
        assert!(FileFilters::new(Some(" "), None).matches(path, title));
    }

    /// Made-up conversation stores of two apps, in place of this PC's: a folder of files (Oh My
    /// Pi) and one database (OpenCode).
    struct MadeUpStores {
        dir: tempfile::TempDir,
        before: [(&'static str, Option<std::ffi::OsString>); 2],
    }

    impl MadeUpStores {
        /// The caller holds `JOB_TESTS`: the places come from this process's environment.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let before = [("PI_CODING_AGENT_DIR", "pi"), ("XDG_DATA_HOME", "share")].map(
                |(name, folder)| {
                    let before = std::env::var_os(name);
                    std::env::set_var(name, dir.path().join(folder));
                    (name, before)
                },
            );
            std::fs::create_dir_all(dir.path().join("pi/sessions")).unwrap();
            std::fs::create_dir_all(dir.path().join("share/opencode")).unwrap();
            Self { dir, before }
        }

        fn file(&self, name: &str, text: &[u8]) -> hangar_core::SessionDiscoveryCandidate {
            let path = self.dir.path().join("pi/sessions").join(name);
            std::fs::write(&path, text).unwrap();
            conversation(&path.to_string_lossy())
        }

        /// Conversations of one database, each with one message. It is left as OpenCode leaves
        /// it: in WAL mode, so every first open of it takes a lock the others wait for.
        fn database(&self, texts: &[String]) -> Vec<hangar_core::SessionDiscoveryCandidate> {
            let path = self.dir.path().join("share/opencode/opencode.db");
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE session(id TEXT PRIMARY KEY);
                 CREATE TABLE message(id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
                 CREATE TABLE part(id TEXT, message_id TEXT, time_created INTEGER, data TEXT);",
            )
            .unwrap();
            for (index, text) in texts.iter().enumerate() {
                let part = serde_json::json!({ "type": "text", "text": text }).to_string();
                conn.execute(
                    "INSERT INTO message VALUES (?1, ?1, 1, '{\"role\":\"user\"}')",
                    [index.to_string()],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO part VALUES (?1, ?1, 1, ?2)",
                    [index.to_string(), part],
                )
                .unwrap();
            }
            let path = path.to_string_lossy();
            let reference = |index| conversation(&format!("{path}#opencode-session={index}"));
            (0..texts.len()).map(reference).collect()
        }
    }

    impl Drop for MadeUpStores {
        fn drop(&mut self) {
            for (name, before) in &self.before {
                match before {
                    Some(before) => std::env::set_var(name, before),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    fn conversation(path: &str) -> hangar_core::SessionDiscoveryCandidate {
        hangar_core::SessionDiscoveryCandidate {
            path: path.to_string(),
            display_name: "A made-up conversation".to_string(),
            source_kind: "test".to_string(),
            source_label: "Test".to_string(),
            session_kind: "chat".to_string(),
            confidence: "high".to_string(),
            linked_project_paths: Vec::new(),
            linked_registered_project_ids: Vec::new(),
            association: "loose_session".to_string(),
            modified_ms: None,
        }
    }

    fn read_made_up(
        conversations: &[hangar_core::SessionDiscoveryCandidate],
        query: &str,
    ) -> DeepSearchStatus {
        fresh_job(0);
        let request = DeepSearchRequest {
            query: query.to_string(),
            project_id: None,
            everything: false,
            include_generated: false,
        };
        let filters = FileFilters::default();
        read_conversations(conversations, &request, &filters, &terms(query), 0);
        deep_search_status("deep-test-0", 0).unwrap()
    }

    /// Several readers, and still the same results in the list's order: a long conversation
    /// first, and many in one database, which only one reader opens at a time.
    #[test]
    fn conversations_read_at_once_are_all_found_in_the_lists_order() {
        let _turn = JOB_TESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stores = MadeUpStores::new();
        let mut long = "{\"text\":\"nothing here\"}\n".repeat(200_000);
        long.push_str("{\"text\":\"zebra42 at the very end\"}\n");
        let mut list = vec![stores.file("long.jsonl", long.as_bytes())];
        let texts: Vec<String> = (0..40)
            .map(|index| format!("zebra42 number {index}"))
            .collect();
        for (index, kept_in_database) in stores.database(&texts).into_iter().enumerate() {
            list.push(kept_in_database);
            let word = if index % 4 == 0 { "giraffe" } else { "zebra42" };
            let line = format!("{{\"text\":\"{word} in file {index}\"}}\n");
            list.push(stores.file(&format!("short-{index}.jsonl"), line.as_bytes()));
        }
        let status = read_made_up(&list, "zebra42");
        let found: Vec<_> = status
            .hits
            .iter()
            .map(|hit| hit.session_path.clone().unwrap())
            .collect();
        let expected: Vec<_> = list
            .iter()
            .filter(|session| {
                let name = session.path.rsplit("short-").next().unwrap();
                let short = name
                    .strip_suffix(".jsonl")
                    .and_then(|n| n.parse::<usize>().ok());
                short.is_none_or(|index| index % 4 != 0)
            })
            .map(|session| session.path.clone())
            .collect();
        assert_eq!(found, expected);
        assert_eq!((status.skipped_files, status.files_read), (0, 81));
    }

    /// A conversation that can't be read is counted as skipped. The note shown in its place is
    /// not its text, so the note's words find nothing.
    #[test]
    fn a_conversation_that_cannot_be_read_counts_as_skipped() {
        let _turn = JOB_TESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stores = MadeUpStores::new();
        let mut list = stores.database(&["the conversation itself".to_string()]);
        // A database this version can't read, and a file in a format it doesn't know.
        let database = stores.dir.path().join("share/opencode/opencode.db");
        let conn = rusqlite::Connection::open(&database).unwrap();
        conn.execute_batch("ALTER TABLE part RENAME COLUMN data TO content")
            .unwrap();
        drop(conn);
        list.push(stores.file("binary.pb", b"\x0a\x12\0\0the conversation itself"));
        for session in &list {
            let shown = crate::session_preview(session.path.clone(), false).unwrap();
            assert!(shown.text.contains("The conversation itself is unchanged"));
        }
        let status = read_made_up(&list, "conversation itself");
        assert_eq!(status.hits, Vec::new());
        assert_eq!((status.skipped_files, status.files_read), (2, 0));
    }

    /// The conversation view, a search and AI apps all read a conversation through the same
    /// function, which lets one reader at a time into each file.
    #[test]
    fn one_reader_at_a_time_for_each_conversation_file() {
        let _turn = JOB_TESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stores = MadeUpStores::new();
        let kept = stores.database(&["first".to_string(), "second".to_string()]);
        let plain = stores.file("plain.jsonl", b"{\"text\":\"third\"}\n");
        let read = |session: &hangar_core::SessionDiscoveryCandidate| {
            crate::session_preview_window(session.path.clone(), false, None, true)
                .unwrap()
                .text
        };
        let (file, _) = crate::resolve_allowed_session_file(&kept[0].path).unwrap();
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let reading = crate::ConversationFileTurn::wait_for(&file, || false);
            scope.spawn(|| {
                let _app = hangar_core::AiCausedQuestions::begin_for_app("Test");
                sent.send(read(&kept[1])).unwrap()
            });
            assert!(
                received.recv_timeout(Duration::from_millis(600)).is_err(),
                "another conversation of the same database waits"
            );
            assert!(read(&plain).contains("third"), "another file doesn't");
            // The person doesn't queue behind them.
            let asked = Instant::now();
            assert!(read(&kept[0]).contains("first"));
            assert!(asked.elapsed() < Duration::from_secs(10));
            // A search that is stopped while it waits reads nothing.
            assert!(crate::session_preview_for_search(kept[0].path.clone(), || true).is_none());
            drop(reading);
            let text = received.recv_timeout(Duration::from_secs(60)).unwrap();
            assert!(text.contains("second"), "{text}");
        });
    }

    #[test]
    fn everything_leaves_generated_folders_out_unless_ticked_and_never_reads_private_files() {
        let _turn = JOB_TESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::open(temp.path().join("data").join("code-hangar.db")).unwrap();
        let started = Instant::now();
        while state.startup_status().state != "ready" {
            assert_ne!(state.startup_status().state, "failed");
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = temp.path().join("rocket");
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/app.ts"), "export const fuel = 'zebra42';\n").unwrap();
        std::fs::write(
            root.join("node_modules/pkg/index.js"),
            "module.exports = 'zebra42';\n",
        )
        .unwrap();
        std::fs::write(root.join(".env"), "TOKEN=zebra42\n").unwrap();
        // Another working copy of the project (a worktree: its .git is a file) is left out too.
        std::fs::create_dir_all(root.join("wt/src")).unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: C:/repo/.git/worktrees/wt\n").unwrap();
        // A submodule's .git is a file too, but its files are its own source.
        std::fs::create_dir_all(root.join("sub/src")).unwrap();
        std::fs::write(root.join("sub/.git"), "gitdir: ../.git/modules/sub\n").unwrap();
        std::fs::write(
            root.join("sub/src/x.ts"),
            "export const fuel = 'zebra42';\n",
        )
        .unwrap();
        std::fs::write(
            root.join("wt/src/app.ts"),
            "export const fuel = 'zebra42';\n",
        )
        .unwrap();
        // A kind of file without text is skipped unopened, even when its bytes would match.
        std::fs::write(root.join("logo.png"), "zebra42\n").unwrap();
        // Enough files that several readers share the work.
        for index in 0..40 {
            std::fs::write(root.join(format!("src/filler{index}.txt")), "nothing\n").unwrap();
        }
        let project = crate::roots_add(&state, root.to_string_lossy().to_string()).unwrap();
        let job_id =
            crate::scan_start(&state, Some(vec![project.id]), Some("balanced".into())).unwrap();
        loop {
            let status = crate::scan_status(&state, job_id.clone()).unwrap();
            if status.state != "running" && status.state != "cancelling" {
                assert_eq!(status.state, "completed", "{status:?}");
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);

        // The project lives next to Code Hangar's data here; that folder is still skipped,
        // whatever the letter case.
        let own = temp.path().join("DATA").to_string_lossy().to_lowercase();

        // By default generated folders (node_modules, build output…) are left out, and counted.
        fresh_job(0);
        let request = DeepSearchRequest {
            query: "zebra42".to_string(),
            project_id: None,
            everything: true,
            include_generated: false,
        };
        search_project_files(
            &state,
            &request,
            &FileFilters::default(),
            &terms("zebra42"),
            0,
            Some(&own),
        )
        .unwrap();
        let status = deep_search_status("deep-test-0", 0).unwrap();
        let mut paths: Vec<&str> = status.hits.iter().map(|hit| hit.path.as_str()).collect();
        paths.sort();
        assert_eq!(paths, vec!["src/app.ts", "sub/src/x.ts"], "{paths:?}");
        assert_eq!(
            status.generated_folders_skipped, 2,
            "node_modules and the worktree copy"
        );

        // Ticked: they are read too.
        fresh_job(0);
        let request = DeepSearchRequest {
            include_generated: true,
            ..request
        };
        search_project_files(
            &state,
            &request,
            &FileFilters::default(),
            &terms("zebra42"),
            0,
            Some(&own),
        )
        .unwrap();
        let status = deep_search_status("deep-test-0", 0).unwrap();
        let mut paths: Vec<&str> = status.hits.iter().map(|hit| hit.path.as_str()).collect();
        paths.sort();
        assert_eq!(
            paths,
            vec![
                "node_modules/pkg/index.js",
                "src/app.ts",
                "sub/src/x.ts",
                "wt/src/app.ts"
            ],
            "{paths:?}"
        );
        let app = status
            .hits
            .iter()
            .find(|hit| hit.path == "src/app.ts")
            .unwrap();
        assert_eq!(app.kind, "file");
        assert!(app.node_id.is_some(), "a scanned file opens in the app");
        assert_eq!(app.snippet, "Line 1: export const fuel = 'zebra42';");
        let heavy = status
            .hits
            .iter()
            .find(|hit| hit.path.starts_with("node_modules"))
            .unwrap();
        assert!(
            heavy.node_id.is_none(),
            "files inside heavy folders aren't in the list"
        );

        // The same path and filename criteria apply before reading text and databases.
        let scope = root.join("src/reference");
        std::fs::create_dir_all(&scope).unwrap();
        for path in [
            scope.join("kept_file.txt"),
            scope.join("keptXfile.txt"),
            root.join("kept_file.txt"),
        ] {
            std::fs::write(path, "zebra42").unwrap();
        }
        let conn = rusqlite::Connection::open(scope.join("kept_items.db")).unwrap();
        conn.execute_batch("CREATE TABLE notes(body TEXT); INSERT INTO notes VALUES ('zebra42');")
            .unwrap();
        drop(conn);
        fresh_job(0);
        let filters = FileFilters::new(Some(r"SRC\REF"), Some(" kept_ "));
        search_project_files(&state, &request, &filters, &terms("zebra42"), 0, Some(&own)).unwrap();
        let filtered = deep_search_status("deep-test-0", 0).unwrap();
        assert_eq!(filtered.files_read, 2);
        let mut hits: Vec<_> = filtered
            .hits
            .iter()
            .map(|hit| (hit.kind.as_str(), hit.path.as_str()))
            .collect();
        hits.sort();
        assert_eq!(
            hits,
            [
                ("database", "src/reference/kept_items.db"),
                ("file", "src/reference/kept_file.txt")
            ]
        );
    }

    #[test]
    fn stop_ends_only_its_own_search_and_keeps_its_results() {
        let _turn = JOB_TESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        fresh_job(generation);
        let id = format!("deep-test-{generation}");
        let hit = DeepSearchHit {
            id: 0,
            kind: "file".to_string(),
            project_id: Some(1),
            node_id: None,
            title: "a.txt".to_string(),
            path: "a.txt".to_string(),
            session_path: None,
            snippet: "Line 1: x".to_string(),
            match_bytes: None,
        };
        assert!(push_hit(
            generation,
            hit.clone(),
            PathBuf::from("C:/x/a.txt")
        ));
        // A Stop for another search changes nothing.
        deep_search_cancel("deep-older");
        assert!(!stopped(generation));
        deep_search_cancel(&id);
        assert!(stopped(generation));
        let status = deep_search_status(&id, 0).unwrap();
        assert_eq!(status.state, "stopped");
        assert_eq!(status.hit_count, 1);
        assert_eq!(status.hits[0].id, 1);
        // A stopped search adds nothing more.
        assert!(!push_hit(generation, hit, PathBuf::from("C:/x/b.txt")));
        assert_eq!(deep_search_status(&id, 0).unwrap().hit_count, 1);
    }

    #[test]
    fn the_immutable_uri_survives_spaces_and_hashes() {
        assert_eq!(
            immutable_sqlite_uri(Path::new(r"C:\My Data\a#b.db")),
            "file:///C:/My%20Data/a%23b.db?immutable=1"
        );
    }
}
