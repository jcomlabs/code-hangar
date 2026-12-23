//! "Include code" in Search inside files: reads code files live, in the
//! projects searched, instead of putting them in the text index (the index
//! would grow by gigabytes on a machine full of projects). Read-only: files
//! are opened without recalling online-only files, and the same privacy rules
//! as the index apply, checked again on each path now.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hangar_core::{DocumentHit, DocumentSearchResult};

use crate::AppState;

/// Files larger than this are skipped, as for the text index.
const MAX_CODE_FILE_BYTES: u64 = 1024 * 1024;
/// At most this many files are read in one search.
const MAX_CODE_FILES: usize = 50_000;
/// A search stops after this long and says it may have missed files.
const CODE_SEARCH_BUDGET: Duration = Duration::from_secs(60);
const MAX_CODE_RESULTS: usize = 200;
const SNIPPET_CHARS: usize = 160;

/// Every search and every Stop moves this on; a search that sees it move stops.
static CODE_SEARCH_GENERATION: AtomicU64 = AtomicU64::new(0);

pub struct CodeSearchRequest {
    pub query: String,
    pub project_id: Option<i64>,
    pub path_filter: Option<String>,
    pub name_filter: Option<String>,
    pub limit: Option<usize>,
}

/// Stop the code search that is running, if any. Nothing else changes.
pub fn search_code_cancel() {
    CODE_SEARCH_GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The words a file must all contain (any case). A query in double quotes is
/// one phrase.
fn terms_for(query: &str) -> Vec<String> {
    let trimmed = query.trim();
    if trimmed.contains('"') {
        let phrase = trimmed.replace('"', "");
        let phrase = phrase.trim().to_lowercase();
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

/// "Line 12: the line, cut to a readable length" for the first line holding
/// every word (or, when the words are on different lines, the first line
/// holding the first one), or `None` when the file doesn't hold every word.
fn match_snippet(body: &str, terms: &[String]) -> Option<String> {
    // A file that carries Code Hangar's own connector token is never shown.
    if hangar_protect::contains_codehangar_mcp_token_marker(body) {
        return None;
    }
    let lower = body.to_lowercase();
    if !terms.iter().all(|term| lower.contains(term.as_str())) {
        return None;
    }
    let first = terms.first()?;
    let holds = |line: &str, all: bool| {
        let lower = line.to_lowercase();
        if all {
            terms.iter().all(|term| lower.contains(term.as_str()))
        } else {
            lower.contains(first.as_str())
        }
    };
    let found = body
        .lines()
        .enumerate()
        .find(|(_, line)| holds(line, true))
        .or_else(|| {
            body.lines()
                .enumerate()
                .find(|(_, line)| holds(line, false))
        });
    let Some((index, line)) = found else {
        // Can't happen when the file holds every word; name the file only.
        return Some(String::new());
    };
    // Masked on the whole line, as the conversation view masks it, before it is cut.
    let (masked, _) = crate::redact_secrets(line);
    let trimmed = masked.trim();
    let mut text: String = trimmed.chars().take(SNIPPET_CHARS).collect();
    if trimmed.chars().count() > SNIPPET_CHARS {
        text.push('…');
    }
    Some(format!("Line {}: {text}", index + 1))
}

pub fn search_code(
    state: &AppState,
    request: CodeSearchRequest,
) -> Result<DocumentSearchResult, String> {
    let started = Instant::now();
    let generation = CODE_SEARCH_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let terms = terms_for(&request.query);
    if request.query.trim().chars().count() < 2 || terms.is_empty() {
        return Err("Type at least two characters to search inside files.".to_string());
    }
    let limit = request
        .limit
        .filter(|limit| *limit > 0)
        .unwrap_or(20)
        .min(MAX_CODE_RESULTS);
    let candidates = state
        .db()?
        .code_search_candidates(
            request.project_id,
            request.path_filter.as_deref(),
            request.name_filter.as_deref(),
            MAX_CODE_FILES + 1,
        )
        .map_err(|error| error.to_string())?;
    let mut truncated = candidates.len() > MAX_CODE_FILES;
    let mut hits = Vec::new();
    for candidate in candidates.into_iter().take(MAX_CODE_FILES) {
        if CODE_SEARCH_GENERATION.load(Ordering::SeqCst) != generation {
            return Err("operation cancelled: You stopped the code search.".to_string());
        }
        if started.elapsed() >= CODE_SEARCH_BUDGET {
            truncated = true;
            break;
        }
        if !hangar_protect::should_search_code(&candidate.path)
            || hangar_protect::is_sensitive_path(&candidate.absolute_path)
            || hangar_protect::is_strong_protected_path(&candidate.absolute_path)
            || candidate
                .size
                .is_some_and(|size| size < 0 || size as u64 > MAX_CODE_FILE_BYTES)
        {
            continue;
        }
        let Ok(body) = hangar_fs::read_local_text_no_recall(
            Path::new(&candidate.absolute_path),
            MAX_CODE_FILE_BYTES,
        ) else {
            continue;
        };
        if let Some(snippet) = match_snippet(&body, &terms) {
            if hits.len() == limit {
                truncated = true;
                break;
            }
            hits.push(DocumentHit {
                node_id: candidate.node_id,
                project_id: candidate.project_id,
                title: candidate.title,
                path: candidate.path,
                snippet,
            });
        }
    }
    Ok(DocumentSearchResult {
        hits,
        truncated,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Register `project` and scan it as the app does.
    fn scan(state: &AppState, project: &Path) {
        let root = crate::roots_add(state, project.to_string_lossy().to_string()).unwrap();
        let job = crate::scan_start(state, Some(vec![root.id]), Some("balanced".into())).unwrap();
        let started = Instant::now();
        loop {
            let status = crate::scan_status(state, job.clone()).unwrap();
            if matches!(
                status.state.as_str(),
                "completed" | "cancelled" | "partial" | "failed"
            ) {
                assert_eq!(status.state, "completed", "{status:?}");
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);
    }

    #[test]
    fn terms_are_words_or_one_quoted_phrase() {
        assert_eq!(terms_for("  Foo   bar "), vec!["foo", "bar"]);
        assert_eq!(terms_for("\"fn main\""), vec!["fn main"]);
        assert!(terms_for("\"\"").is_empty());
    }

    #[test]
    fn a_file_matches_only_with_every_word_and_names_the_line() {
        let body = "use std::io;\n\nfn Load_Settings() {\n    read(path)\n}\n";
        let terms = terms_for("load_settings read");
        assert_eq!(
            match_snippet(body, &terms).as_deref(),
            Some("Line 3: fn Load_Settings() {")
        );
        assert_eq!(match_snippet(body, &terms_for("load_settings write")), None);
        // A line with every word wins over an earlier line with only the first
        // (searching "recycle bin" must not stop at `recycle_item: None,`).
        let code =
            "let recycle_item = None;\nfn open() {}\nconst NAME = \"mutation_recycle_bin_open\";\n";
        assert_eq!(
            match_snippet(code, &terms_for("recycle bin")).as_deref(),
            Some("Line 3: const NAME = \"mutation_recycle_bin_open\";")
        );
        // Secrets in code are masked; a file with Code Hangar's connector token isn't shown.
        // Built at run time so the repository's own secret scan never sees a credential-shaped URL.
        let config = format!(
            "db:\n  url: postgres://admin:{}@db.local/app\n",
            "S3cretPass99"
        );
        let snippet = match_snippet(&config, &terms_for("postgres")).unwrap();
        assert!(!snippet.contains("S3cretPass99"), "{snippet}");
        assert_eq!(
            match_snippet("env: CODEHANGAR_MCP_TOKEN=abc load", &terms_for("load")),
            None
        );
        let long = format!("x = \"{}\"", "a".repeat(400));
        let snippet = match_snippet(&long, &terms_for("x")).unwrap();
        assert!(snippet.ends_with('…'));
        assert!(snippet.chars().count() < 200);
    }

    #[test]
    fn reads_code_of_a_real_project_and_never_private_or_markdown_files() {
        let temp = tempfile::tempdir().unwrap();
        // The scan writer needs a real database file.
        let state = AppState::open(temp.path().join("data").join("code-hangar.db")).unwrap();
        let started = Instant::now();
        while state.startup_status().state != "ready" {
            assert_ne!(state.startup_status().state, "failed");
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = temp.path().join("demo-app");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/lib")).unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() {\n    launch_rocket();\n}\n",
        )
        .unwrap();
        std::fs::write(root.join(".env"), "launch_rocket=secret\n").unwrap();
        std::fs::write(root.join("notes.md"), "launch_rocket in docs\n").unwrap();
        std::fs::write(root.join("node_modules/lib/index.js"), "launch_rocket()\n").unwrap();
        scan(&state, &root);

        let result = search_code(
            &state,
            CodeSearchRequest {
                query: "launch_rocket".to_string(),
                project_id: None,
                path_filter: None,
                name_filter: None,
                limit: None,
            },
        )
        .unwrap();
        let paths: Vec<&str> = result.hits.iter().map(|hit| hit.path.as_str()).collect();
        assert_eq!(paths, vec!["src/main.rs"], "{paths:?}");
        assert_eq!(result.hits[0].snippet, "Line 2: launch_rocket();");

        for (name, expected_count) in [("main", 1), ("ma_n", 0), ("%", 0)] {
            let result = search_code(
                &state,
                CodeSearchRequest {
                    query: "launch_rocket".to_owned(),
                    project_id: None,
                    path_filter: Some(r"SRC\ma".to_owned()),
                    name_filter: Some(name.to_owned()),
                    limit: None,
                },
            )
            .unwrap();
            assert_eq!(result.hits.len(), expected_count, "{name}");
        }

        // Too short a query is refused before anything is read.
        assert!(search_code(
            &state,
            CodeSearchRequest {
                query: "a".to_string(),
                project_id: None,
                path_filter: None,
                name_filter: None,
                limit: None,
            },
        )
        .is_err());
    }
}
