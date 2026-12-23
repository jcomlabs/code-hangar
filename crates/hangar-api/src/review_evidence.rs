//! Shared host evidence, independent of any local inference runtime.
use hangar_core::OperationPlan;
use hangar_intelligence::{EvidenceBundle, EvidenceFact, SCHEMA};

/// The limitation every cleanup check's findings start with. A question about a link hold
/// replaces it with narrower ones (decision_provider.rs): what Code Hangar's link index doesn't
/// read always stays (`REFERENCES_INDEX_SCOPE`), and the folder-name clue stays unless its own
/// facts show more.
pub(crate) const SCOPE_LIMITATION: &str = "References outside the analysed scope may be unknown. Folder names are untrusted clues, not proof of regenerability.";

/// A cleanup check as this thread's second opinion may use it: whole for the person. An AI app
/// reads what is sent, so of the links from other projects it gets one row that says there is
/// something, never how many or to which file, and no link copied from a file it isn't handed.
pub(crate) fn plan_for_this_answer(
    state: &crate::AppState,
    mut plan: OperationPlan,
) -> Result<OperationPlan, String> {
    #[cfg(feature = "agent_automation")]
    if hangar_core::answering_ai_app() {
        let db = state.db()?;
        hide_links_from_an_app(&mut plan.dangling_after, &mut crate::copied_text_gate(&db));
    }
    #[cfg(not(feature = "agent_automation"))]
    let _ = (state, &mut plan);
    Ok(plan)
}

const LINKS_ELSEWHERE: &str = "something in it";

#[cfg_attr(not(feature = "agent_automation"), allow(dead_code))]
fn hide_links_from_an_app(
    rows: &mut Vec<hangar_core::DanglingAfter>,
    copied_text_may_go: &mut dyn FnMut(i64) -> bool,
) {
    let elsewhere = rows.iter().find(|link| link.cross_project).cloned();
    rows.retain(|link| !link.cross_project);
    for link in rows.iter_mut().filter(|link| is_already_broken_link(link)) {
        if !copied_text_may_go(link.referrer_node_id) {
            link.missing_path = "a file it names".to_string();
        }
    }
    rows.extend(elsewhere.map(|link| hangar_core::DanglingAfter {
        referrer_node_id: 0,
        path: String::new(),
        missing_path: LINKS_ELSEWHERE.to_string(),
        project_id: None,
        project_name: None,
        ..link
    }));
}

/// The one row [`hide_links_from_an_app`] leaves for every link from another project.
fn stands_for_links_elsewhere(link: &hangar_core::DanglingAfter) -> bool {
    link.cross_project && link.referrer_node_id == 0 && link.missing_path == LINKS_ELSEWHERE
}

pub fn evidence_from_plan(plan: &OperationPlan) -> EvidenceBundle {
    let mut blockers = Vec::new();
    for (blocked, reason) in [
        (plan.plan_stale, "The preview no longer matches the target."),
        (
            !plan.protected_hits.is_empty(),
            "Protected objects are present.",
        ),
        (
            !plan.sensitive_files.is_empty(),
            "Sensitive objects are present.",
        ),
        (
            !plan.shared_assets.is_empty(),
            "Objects have references from other projects.",
        ),
        // Same blocker, same rows, worded for what the rows are. When every row sits inside
        // the checked files, nothing outside breaks, but the person should still look at
        // them first: a link already broken, or one Code Hangar couldn't read, is a reason
        // to check before cleaning up. Dropping the blocker would loosen the answer's
        // gating, so it stays.
        (
            !plan.dangling_after.is_empty(),
            already_there_blocker(&plan.dangling_after),
        ),
        (
            !plan.git_warnings.is_empty(),
            "Git evidence requires review.",
        ),
        (
            !plan.external_services_unaffected,
            "The external-service boundary is unknown.",
        ),
    ] {
        if blocked {
            blockers.push(reason.into());
        }
    }
    let mut limitations = vec![SCOPE_LIMITATION.into()];
    let complete = plan_evidence_complete(plan);
    if !complete {
        limitations.push("Inventory or reference evidence is incomplete.".into());
    }
    if plan.items.len() > 24 {
        limitations.push("Only the first 24 preview entries were supplied to the model.".into());
    }
    let mut facts = vec![EvidenceFact {
        id: "inventory".into(),
        source: "local operation preview".into(),
        text: inventory_text(plan),
    }];
    // No absolute paths, file bodies or protected/sensitive names cross this boundary.
    if plan.protected_hits.is_empty() && plan.sensitive_files.is_empty() {
        facts.push(EvidenceFact {
            id: "target".into(),
            source: "inventory name (untrusted)".into(),
            text: bounded_label(&plan.target.display_name),
        });
        for (index, item) in plan.items.iter().take(24).enumerate() {
            facts.push(EvidenceFact {
                id: format!("entry-{index}"),
                source: "inventory entry (untrusted name)".into(),
                text: format!(
                    "{}; kind={}; apparent bytes={}; partial={}",
                    bounded_label(&item.display_name),
                    bounded_label(&item.item_kind),
                    item.size_apparent,
                    item.partial
                ),
            });
        }
    }
    EvidenceBundle {
        schema: SCHEMA.into(),
        project_id: plan.target.project_id,
        target_node_id: plan.target.node_id,
        target_fingerprint: plan.target_fingerprint.clone(),
        facts,
        limitations,
        blockers,
        coverage_complete: complete && plan.items.len() <= 24,
        // Interpretation does not establish executor eligibility. Until the existing
        // executor can attest eligibility for this snapshot, only keep/inspect is offered.
        plan_eligible: false,
    }
}

/// Whether the preview's inventory and reference evidence is complete (never counting how
/// many preview entries are supplied).
pub fn plan_evidence_complete(plan: &OperationPlan) -> bool {
    !plan.partial_footprint
        && plan.relationship_evidence_complete
        && !plan.dangling_truncated
        && !plan.items.iter().any(|i| i.partial)
}

/// The plan in counts a reviewer can use: how many files the action would take and their size,
/// how many private or protected files stay, and the known links. The number of preview rows
/// says nothing to a reviewer (a whole project is one row), so it is never sent.
fn inventory_text(plan: &OperationPlan) -> String {
    let scope = &plan.mutation_scope;
    let files = |count: u64| {
        if count == 1 {
            "1 file".to_string()
        } else {
            format!("{count} files")
        }
    };
    // A dependency or build folder (node_modules, target...) is kept as one item, never
    // listed file by file: say so with its size, never "0 files".
    let kept_whole = if scope.unlisted_folder_count > 0 {
        format!(
            " Folders kept as one item, not listed file by file (a dependency, environment or build folder): {} ({} in all); a delete takes them only when the person ticks them.",
            scope.unlisted_folder_count,
            size_text(plan.recoverable_bytes.owned)
        )
    } else {
        String::new()
    };
    let elsewhere = plan.dangling_after.iter().any(stands_for_links_elsewhere);
    format!(
        "Target kind: {}. Files a delete or move would take: {} ({}).{kept_whole} Private or protected files that stay: {}. Known shared objects: {}. Known affected references: {}{}.",
        bounded_label(&plan.target.kind),
        files(scope.file_count),
        size_text(scope.file_bytes),
        scope.protected_file_count,
        plan.shared_assets.len(),
        would_break_count(&plan.dangling_after) - usize::from(elsewhere),
        if elsewhere {
            ", and some in other projects"
        } else {
            ""
        }
    ) + &already_there_inventory_suffix(&plan.dangling_after)
}

/// Sizes the way Windows Explorer writes them (1 KB = 1,024 bytes).
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match (unit, bytes) {
        (0, 1) => "1 byte".to_string(),
        (0, _) => format!("{bytes} bytes"),
        _ => format!("about {value:.1} {}", UNITS[unit]),
    }
}

/// True for a problem the plan found inside the checked files (hangar-plan `dangling_after`,
/// local rows, which carry the link check's issue kind): cleaning up can't break it. A link
/// that WOULD break comes from another file and points into the check: its kind is
/// "markdown_link" or "workflow", or it sits in another project. The page's
/// `isAlreadyBrokenLink` (apps/desktop/src/ui.tsx) uses the same rule.
pub(crate) fn is_already_broken_link(link: &hangar_core::DanglingAfter) -> bool {
    !link.cross_project
        && link.dependency_kind != "markdown_link"
        && link.dependency_kind != "workflow"
}

/// One already-broken row in the page's words (`dependentSentence`, apps/desktop/src/ui.tsx),
/// without the closing full stop. Names are untrusted and bounded.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
pub(crate) fn already_broken_sentence(link: &hangar_core::DanglingAfter) -> String {
    let path = bounded_label(&link.path);
    let target = bounded_label(&link.missing_path);
    match link.dependency_kind.as_str() {
        "unresolved_markdown_link" | "missing_model_reference" => {
            format!("{path} links to {target}, which isn't there now")
        }
        "ambiguous_markdown_link" | "ambiguous_model_reference" => {
            format!("{path} links to {target}, which matches more than one file")
        }
        // The target of an unreadable workflow is the workflow itself.
        "workflow_unparsed" | "workflow_parse_error" => {
            format!("Code Hangar couldn't read the links in {path}")
        }
        _ => format!("Code Hangar found a problem with the link from {path} to {target}"),
    }
}

/// How many rows would break after a cleanup (the rows `is_already_broken_link` leaves out).
pub(crate) fn would_break_count(rows: &[hangar_core::DanglingAfter]) -> usize {
    rows.iter()
        .filter(|link| !is_already_broken_link(link))
        .count()
}

fn is_missing_target_kind(kind: &str) -> bool {
    matches!(kind, "unresolved_markdown_link" | "missing_model_reference")
}

/// The already-there group's count in the page's words (`alreadyBrokenCountLabel`,
/// apps/desktop/src/ui.tsx): "1 link already broken" only when every row is a missing
/// target, otherwise "2 link problems already there".
pub(crate) fn already_there_lead<'a>(
    rows: impl IntoIterator<Item = &'a hangar_core::DanglingAfter>,
) -> String {
    let mut count = 0usize;
    let mut all_missing = true;
    for link in rows {
        count += 1;
        all_missing &= is_missing_target_kind(&link.dependency_kind);
    }
    match (all_missing, count == 1) {
        (true, true) => "1 link already broken".to_string(),
        (true, false) => format!("{count} links already broken"),
        (false, true) => "1 link problem already there".to_string(),
        (false, false) => format!("{count} link problems already there"),
    }
}

/// The inventory's note on the already-there rows ("" when there are none), so "Known
/// affected references" counts only links that would break.
fn already_there_inventory_suffix(rows: &[hangar_core::DanglingAfter]) -> String {
    let local: Vec<_> = rows
        .iter()
        .filter(|link| is_already_broken_link(link))
        .collect();
    if local.is_empty() {
        return String::new();
    }
    format!(
        " Also {} inside it, which cleaning up doesn't break.",
        already_there_lead(local)
    )
}

/// The blocker for the plan's link rows: unchanged while any would break; when every row
/// is inside the checked files, a true caution instead.
fn already_there_blocker(rows: &[hangar_core::DanglingAfter]) -> &'static str {
    if rows.iter().any(|link| !is_already_broken_link(link)) {
        "Removing this target would affect known references."
    } else if rows
        .iter()
        .all(|link| is_missing_target_kind(&link.dependency_kind))
    {
        "Links inside this target are already broken. Nothing outside it is known to break, but check them before cleaning up."
    } else {
        "Links inside this target are already broken, match more than one file or couldn't be read. Nothing outside it is known to break, but check them before cleaning up."
    }
}

/// How many link names the Second opinion's link facts carry in all: the would-break rows
/// first, then the already-there rows with what is left (22v review: never more names than
/// the single list of 6 sent before).
pub(crate) const LINK_NAME_BUDGET: usize = 6;

/// The Second opinion's link facts: `used-by` (links that would break) and `already-broken`
/// (problems already inside the checked files), sharing one budget of `LINK_NAME_BUDGET`
/// names. Counts stay exact in words ("and N more", or the count alone when no name fits).
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
pub(crate) fn link_facts(rows: &[hangar_core::DanglingAfter]) -> Vec<EvidenceFact> {
    const SOURCE: &str = "Code Hangar's link index (names are untrusted)";
    let (local, forward): (Vec<_>, Vec<_>) =
        rows.iter().partition(|link| is_already_broken_link(link));
    let more = |total: usize, shown: usize| {
        if total > shown {
            format!(" and {} more", total - shown)
        } else {
            String::new()
        }
    };
    let mut facts = Vec::new();
    let forward_shown = forward.len().min(LINK_NAME_BUDGET);
    if !forward.is_empty() {
        let names: Vec<String> = forward
            .iter()
            .take(forward_shown)
            .map(|link| {
                // Another project's name and files aren't part of the question, so they are
                // never sent.
                let from = if link.cross_project {
                    "a file in another project".to_string()
                } else {
                    bounded_label(&link.path)
                };
                format!("{from} links to {}", bounded_label(&link.missing_path))
            })
            .collect();
        facts.push(EvidenceFact {
            id: "used-by".into(),
            source: SOURCE.into(),
            text: format!(
                "Files outside it that link to what it holds, and would break: {}{}.",
                names.join("; "),
                more(forward.len(), forward_shown)
            ),
        });
    }
    if !local.is_empty() {
        let shown = local.len().min(LINK_NAME_BUDGET - forward_shown);
        let lead = already_there_lead(local.iter().copied());
        let tail = if lead.contains("already broken") {
            "so cleaning up doesn't change them"
        } else {
            "so cleaning up doesn't break a link because of them"
        };
        let text = if shown == 0 {
            format!("{lead}, inside the checked files, {tail}.")
        } else {
            let names: Vec<String> = local
                .iter()
                .take(shown)
                .map(|link| already_broken_sentence(link))
                .collect();
            format!(
                "{lead}, inside the checked files, {tail}: {}{}.",
                names.join("; "),
                more(local.len(), shown)
            )
        };
        facts.push(EvidenceFact {
            id: "already-broken".into(),
            source: SOURCE.into(),
            text,
        });
    }
    facts
}

pub(crate) fn bounded_label(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .map(|c| match c {
            '<' | '>' | '[' | ']' => ' ',
            _ => c,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Facts that help a Second opinion (AI Connector). Each fact below is built by the host from
// metadata it already has or can read without following links: fixed words, counts, fixed file
// names and fixed file-type extensions. None carries an absolute path, a name the person chose,
// or any file's contents (a .gitignore is read only to decide yes or no; no line is sent).
// ---------------------------------------------------------------------------------------------
#[cfg(feature = "agent_automation")]
pub(crate) use connector_facts::*;

#[cfg(feature = "agent_automation")]
mod connector_facts {
    use super::{bounded_label, size_text};
    use hangar_intelligence::EvidenceFact;
    use std::path::{Component, Path, PathBuf};

    /// File-type extensions counted as source code. Only these fixed words ever reach the facts.
    const SOURCE_EXTENSIONS: &[&str] = &[
        "rs", "py", "ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "java", "kt", "kts", "c", "cc",
        "cpp", "cxx", "h", "hpp", "cs", "fs", "rb", "php", "swift", "scala", "vue", "svelte",
        "dart", "lua", "sh", "ps1", "sql", "ipynb",
    ];
    /// Files that tools use to download or rebuild dependency and build folders.
    const RECREATE_FILES: &[&str] = &[
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lockb",
        "package.json",
        "Cargo.lock",
        "Cargo.toml",
        "requirements.txt",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "pyproject.toml",
        "go.sum",
        "go.mod",
        "composer.lock",
        "Gemfile.lock",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
    ];
    /// The most .gitignore files read (the project root and the folders down to the target).
    const MAX_GITIGNORE_FILES: usize = 8;
    /// A larger .gitignore isn't read.
    pub(crate) const MAX_GITIGNORE_BYTES: u64 = 64 * 1024;
    /// Files written within this many seconds of each other count as written together.
    const WRITTEN_TOGETHER_SECONDS: i64 = 60 * 60;

    pub(crate) fn fact(id: &str, source: &str, text: String) -> EvidenceFact {
        EvidenceFact {
            id: id.into(),
            source: source.into(),
            text,
        }
    }

    /// One file inside the target, as checked just now (metadata only).
    #[derive(Debug, Clone)]
    pub(crate) struct MemberFile {
        pub name: String,
        pub modified_unix: Option<i64>,
    }

    fn extension(name: &str) -> Option<String> {
        let (stem, extension) = name.rsplit_once('.')?;
        (!stem.is_empty()).then(|| extension.to_ascii_lowercase())
    }

    pub(crate) fn plural(count: u64, one: &str, many: &str) -> String {
        if count == 1 {
            format!("1 {one}")
        } else {
            format!("{count} {many}")
        }
    }

    pub(crate) fn age_words(seconds: i64) -> &'static str {
        const DAY: i64 = 24 * 60 * 60;
        match seconds {
            s if s < DAY => "within the last day",
            s if s < 7 * DAY => "within the last week",
            s if s < 30 * DAY => "within the last 30 days",
            s if s < 365 * DAY => "more than 30 days ago",
            _ => "more than a year ago",
        }
    }

    fn span_words(seconds: i64) -> String {
        const HOUR: i64 = 60 * 60;
        const DAY: i64 = 24 * HOUR;
        match seconds {
            s if s < 2 * DAY => format!("about {} hours", (s + HOUR / 2) / HOUR),
            s if s < 60 * DAY => format!("about {} days", (s + DAY / 2) / DAY),
            s if s < 730 * DAY => format!("about {} months", (s + 15 * DAY) / (30 * DAY)),
            s => format!("about {} years", (s + 182 * DAY) / (365 * DAY)),
        }
    }

    /// Source-code files and last-change times of the files inside the target. `complete` is
    /// false when some entries couldn't be checked, which the facts' source then says.
    pub(crate) fn member_facts(
        files: &[MemberFile],
        complete: bool,
        now_unix: i64,
    ) -> Vec<EvidenceFact> {
        let source = if complete {
            "files inside, checked just now (metadata only)"
        } else {
            "files inside that could be checked just now (metadata only; some couldn't be)"
        };
        member_facts_from(files, source, now_unix)
    }

    fn member_facts_from(files: &[MemberFile], source: &str, now_unix: i64) -> Vec<EvidenceFact> {
        let total = files.len() as u64;
        if total == 0 {
            return vec![fact(
                "files-inside",
                source,
                "No files were found inside.".into(),
            )];
        }
        let mut by_extension = std::collections::BTreeMap::<&'static str, u64>::new();
        for file in files {
            if let Some(found) = extension(&file.name)
                .and_then(|ext| SOURCE_EXTENSIONS.iter().find(|known| **known == ext))
            {
                *by_extension.entry(found).or_default() += 1;
            }
        }
        let source_files: u64 = by_extension.values().sum();
        let mut facts = vec![fact(
            "source-files",
            source,
            if source_files == 0 {
                format!(
                    "Contains source-code files: no. None of its {} has a source-code extension such as .rs, .py, .ts or .js.",
                    plural(total, "file", "files")
                )
            } else {
                let mut top = by_extension.into_iter().collect::<Vec<_>>();
                top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
                let kinds = top
                    .iter()
                    .take(3)
                    .map(|(ext, count)| format!(".{ext} ({count})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Contains source-code files: yes, {source_files} of its {} (most common: {kinds}).",
                    plural(total, "file", "files")
                )
            },
        )];
        let times = files
            .iter()
            .filter_map(|file| file.modified_unix)
            .collect::<Vec<_>>();
        if let (Some(oldest), Some(newest)) = (times.iter().min(), times.iter().max()) {
            let span = newest - oldest;
            let newest_age = age_words((now_unix - newest).max(0));
            facts.push(fact(
                "last-changes",
                source,
                if span <= WRITTEN_TOGETHER_SECONDS {
                    format!(
                        "All {} were last changed within one hour of each other, as an install or a build writes them; no file was changed after that. The newest change was {newest_age}.",
                        plural(times.len() as u64, "file", "files")
                    )
                } else {
                    format!(
                        "Its files were last changed over {}; the newest change was {newest_age}, so some files were changed after the others were written.",
                        span_words(span)
                    )
                },
            ));
        }
        facts
    }

    /// What the target's own name suggests. The name is an untrusted clue and is never quoted.
    pub(crate) fn folder_kind_fact(kind: &str, name: &str) -> Option<EvidenceFact> {
        if kind != "directory" {
            return None;
        }
        let text = match name.to_ascii_lowercase().as_str() {
            "node_modules" | "bower_components" | ".pnpm" | "vendor" => {
                "Its name is the usual name of a folder of downloaded packages (a dependency folder)."
            }
            ".venv" | "venv" | "env" | ".tox" => {
                "Its name is the usual name of a Python environment folder (installed libraries)."
            }
            "target" | "dist" | "build" | "out" | ".next" | ".nuxt" | ".turbo" | ".parcel-cache"
            | "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".cache" | "coverage" => {
                "Its name is the usual name of a folder of build output or caches."
            }
            _ => return None,
        };
        Some(fact(
            "folder-kind",
            "folder name (an untrusted clue, not proof)",
            text.into(),
        ))
    }

    /// Whether the project's .gitignore files list the target.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum GitignoreStatus {
        /// A line matches the target or a folder above it, and no line un-ignores anything.
        Listed,
        /// Every line was checked and none matches.
        NotListed,
        /// The project has no .gitignore on the way to the target.
        NoFile,
        /// A file couldn't be read or a line couldn't be checked.
        Unknown,
    }

    /// The target's path below the project root, as plain names. `None` when the target isn't
    /// strictly inside the root. Windows compares names without case, so this does too.
    pub(crate) fn relative_parts(root: &Path, target: &Path) -> Option<Vec<String>> {
        if target
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return None;
        }
        let lower = |path: &Path| {
            path.components()
                .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
        };
        let (root_parts, target_parts) = (lower(root), lower(target));
        if target_parts.len() <= root_parts.len()
            || target_parts[..root_parts.len()] != root_parts[..]
        {
            return None;
        }
        Some(
            target
                .components()
                .skip(root_parts.len())
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect(),
        )
    }

    /// Reads the .gitignore of the project root and of each folder down to the target's parent
    /// through `read`, which returns `None` when there is no file and `Some(Err)` when there is
    /// one that can't be read. Only literal names and `*`, `?` and `**` are matched. A line
    /// with anything else makes "no match" `Unknown`, and any `!` line makes a match `Unknown`.
    pub(crate) fn gitignore_status(
        root: &Path,
        target: &Path,
        target_is_dir: bool,
        read: impl Fn(&Path) -> Option<Result<String, ()>>,
    ) -> GitignoreStatus {
        let Some(parts) = relative_parts(root, target) else {
            return GitignoreStatus::Unknown;
        };
        let (mut found_file, mut unsure, mut listed, mut negation) = (false, false, false, false);
        let mut dir = PathBuf::from(root);
        for depth in 0..parts.len().min(MAX_GITIGNORE_FILES) {
            if depth > 0 {
                dir.push(&parts[depth - 1]);
            }
            let Some(text) = read(&dir.join(".gitignore")) else {
                continue;
            };
            found_file = true;
            let Ok(text) = text else {
                unsure = true;
                continue;
            };
            let below = &parts[depth..];
            for raw in text.lines() {
                let line = raw.trim_end();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if line.starts_with('!') {
                    negation = true;
                    continue;
                }
                match line_matches(line, below, target_is_dir) {
                    Some(true) => listed = true,
                    Some(false) => {}
                    None => unsure = true,
                }
            }
        }
        if parts.len() > MAX_GITIGNORE_FILES {
            unsure = true;
        }
        match (found_file, listed, negation, unsure) {
            (_, true, false, _) => GitignoreStatus::Listed,
            (_, true, true, _) => GitignoreStatus::Unknown,
            (false, false, _, false) => GitignoreStatus::NoFile,
            (true, false, _, false) => GitignoreStatus::NotListed,
            _ => GitignoreStatus::Unknown,
        }
    }

    /// Whether one .gitignore line matches the path `below` (relative to that .gitignore's
    /// folder) or a folder above it. `None` when the line uses a pattern this doesn't check.
    fn line_matches(line: &str, below: &[String], target_is_dir: bool) -> Option<bool> {
        if line.contains(['[', ']', '\\']) {
            return None;
        }
        let dir_only = line.ends_with('/');
        let pattern = line.trim_end_matches('/');
        let anchored = pattern.trim_start_matches('/').contains('/') || pattern.starts_with('/');
        let pattern = pattern.trim_start_matches('/');
        if pattern.is_empty() {
            return Some(false);
        }
        let segments = pattern.split('/').collect::<Vec<_>>();
        for length in 1..=below.len() {
            let is_dir = length < below.len() || target_is_dir;
            if dir_only && !is_dir {
                continue;
            }
            let path = &below[..length];
            let matched = if anchored {
                path_matches(&segments, path)
            } else {
                glob(pattern, &path[length - 1])
            };
            if matched {
                return Some(true);
            }
        }
        Some(false)
    }

    fn path_matches(pattern: &[&str], path: &[String]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => (0..=path.len()).any(|skip| path_matches(rest, &path[skip..])),
            Some((first, rest)) => path
                .split_first()
                .is_some_and(|(name, tail)| glob(first, name) && path_matches(rest, tail)),
        }
    }

    /// `*` and `?` inside one name.
    fn glob(pattern: &str, name: &str) -> bool {
        let pattern = pattern.chars().collect::<Vec<_>>();
        let name = name.chars().collect::<Vec<_>>();
        let (mut p, mut n, mut star, mut mark) = (0, 0, None, 0);
        while n < name.len() {
            if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
                p += 1;
                n += 1;
            } else if p < pattern.len() && pattern[p] == '*' {
                star = Some(p);
                mark = n;
                p += 1;
            } else if let Some(at) = star {
                p = at + 1;
                mark += 1;
                n = mark;
            } else {
                return false;
            }
        }
        while p < pattern.len() && pattern[p] == '*' {
            p += 1;
        }
        p == pattern.len()
    }

    /// Whether an entry is at a path, read from metadata only: nothing is opened and no link is
    /// followed. Only a provable "not found" is absent: an entry that couldn't be read is never
    /// stated as "no manifest" or "no lockfile".
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Presence {
        /// There: a local entry that isn't a link.
        Found,
        /// Not there: every folder on the way is a local folder that isn't a link, and the entry
        /// itself reads as not found.
        Absent,
        /// Couldn't be checked: not on this PC, a folder on the way is a link or can't be read,
        /// or the entry is a link or can't be read.
        Unknown,
    }

    /// [`Presence`] of `path`, read now on this PC.
    pub(crate) fn presence_now(path: &Path) -> Presence {
        if !hangar_fs::local_metadata_probe_allowed(path) {
            return Presence::Unknown;
        }
        if hangar_fs::local_metadata_entry_exists(path) {
            return Presence::Found;
        }
        if hangar_fs::validate_local_content_ancestors(path).is_err() {
            return Presence::Unknown;
        }
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Presence::Absent,
            _ => Presence::Unknown,
        }
    }

    /// The fixed names of files that recreate dependency or build folders, found next to the
    /// target or at the project root (`presence` reads one path without following links), and
    /// whether any of them couldn't be checked.
    pub(crate) fn recreate_files_present(
        root: &Path,
        target: &Path,
        presence: impl Fn(&Path) -> Presence,
    ) -> (Vec<&'static str>, bool) {
        let mut places = vec![root.to_path_buf()];
        if let Some(parent) = target.parent() {
            if relative_parts(root, target).is_some() && parent != root {
                places.push(parent.to_path_buf());
            }
        }
        let mut present = Vec::new();
        let mut unchecked = false;
        for name in RECREATE_FILES.iter().copied() {
            let mut found = false;
            for place in &places {
                match presence(&place.join(name)) {
                    Presence::Found => found = true,
                    Presence::Absent => {}
                    Presence::Unknown => unchecked = true,
                }
            }
            if found {
                present.push(name);
            }
        }
        (present, unchecked)
    }

    /// How many files and folders are inside the target, as checked just now.
    pub(crate) fn contents_fact(files: u64, folders: u64, complete: bool) -> EvidenceFact {
        fact(
            "contents",
            if complete {
                "files and folders inside, checked just now (metadata only)"
            } else {
                "files and folders inside that could be checked just now (metadata only; some couldn't be)"
            },
            format!(
                "It holds {} in {}.",
                plural(files, "file", "files"),
                plural(folders, "folder", "folders")
            ),
        )
    }

    /// For a whole project: the fixed names of the lockfiles and manifests at its root. They
    /// let tools download the project's dependencies again; they never recreate its own files.
    /// `unchecked`: some of those names couldn't be checked, so none found proves nothing.
    pub(crate) fn project_root_manifest_fact(present: &[&str], unchecked: bool) -> EvidenceFact {
        fact(
            "recreate-files",
            "files at the project root (names only)",
            if present.is_empty() && unchecked {
                "Code Hangar couldn't check whether there is a lockfile or manifest (such as package.json or Cargo.toml) at the project root.".into()
            } else if present.is_empty() {
                "No lockfile or manifest (such as package.json or Cargo.toml) was found at the project root.".into()
            } else {
                format!(
                    "At the project root: {}. Tools use these to download the project's dependencies again; they don't recreate the project's own files.",
                    present.join(", ")
                )
            },
        )
    }

    /// `recreate_unchecked`: some of the names in `recreate`'s list couldn't be checked, so none
    /// found proves nothing.
    pub(crate) fn project_marker_facts(
        gitignore: GitignoreStatus,
        recreate: &[&str],
        recreate_unchecked: bool,
    ) -> Vec<EvidenceFact> {
        let mut facts = Vec::new();
        let text = match gitignore {
            GitignoreStatus::Listed => Some(
                "The project's .gitignore lists it, so Git doesn't keep it in the project's history.",
            ),
            GitignoreStatus::NotListed => Some("The project's .gitignore doesn't list it."),
            GitignoreStatus::NoFile => Some("The project has no .gitignore on the way to it."),
            GitignoreStatus::Unknown => None,
        };
        if let Some(text) = text {
            facts.push(fact(
                "gitignore",
                "project's .gitignore (read on this PC; no line is sent)",
                text.into(),
            ));
        }
        facts.push(fact(
            "recreate-files",
            "project files next to it or at the project root (names only)",
            if recreate.is_empty() && recreate_unchecked {
                "Code Hangar couldn't check whether a lockfile or manifest that tools use to download or rebuild such folders is next to it or at the project root.".into()
            } else if recreate.is_empty() {
                "No lockfile or manifest that tools use to download or rebuild such folders was found next to it or at the project root.".into()
            } else {
                format!(
                    "Files that tools use to download or rebuild such folders are present: {}.",
                    recreate.join(", ")
                )
            },
        ));
        facts
    }

    // ---- The link hold question: rebuild and references ----
    //
    // The AI only advises. With nothing but the generic limitations about references and folder
    // names, Jev could only answer
    // "Check this yourself" by quoting them. These facts say what the host did check, in fixed
    // words and counts: whether the project has what a package tool rebuilds the folder from,
    // and what Code Hangar's own link index found. Never a name or a path, and never more than
    // was checked.

    /// Kept by the link hold question while its link index isn't complete.
    pub(crate) const REFERENCES_MAY_BE_UNKNOWN: &str =
        "References outside the analysed scope may be unknown.";
    /// Always kept by the link hold question: what Code
    /// Hangar's link index doesn't read, so its count never reads as every reference there is.
    /// The index reads only the bodies of the project's docs (`hangar_protect::should_index_body`,
    /// up to 1 MB each) and its workflow files, as the last scan found them.
    pub(crate) const REFERENCES_INDEX_SCOPE: &str = "Code Hangar's link index reads only the project's docs (up to 1 MB each) and its workflow files, as the last scan found them. Links in any other file (program code, other Markdown files, private files) or in another project aren't read, so references from them may be unknown.";
    /// Kept by a question whose facts count a delete's own list: no file is opened to count it.
    pub(crate) const IN_USE_NOT_CHECKED: &str = "No file was opened for these findings, so Code Hangar can't tell whether one is open in another program. The delete keeps any file it finds open, so it may take fewer files than counted here.";
    /// Kept by a question whose facts count a delete's own list when not every file of it could
    /// be checked (its last change or its number of names couldn't be read).
    pub(crate) const LIST_NOT_COMPLETE: &str =
        "Not every file in this list could be checked just now, so its counts may be incomplete.";
    /// Kept by the link hold question unless the rebuild fact establishes the whole list.
    pub(crate) const NAMES_ARE_CLUES: &str =
        "Folder names are untrusted clues, not proof of regenerability.";
    /// What the rebuild fact still doesn't check when it establishes the whole list.
    pub(crate) const NOT_COMPARED_WITH_LOCKFILE: &str = "Code Hangar recognises a package or build folder by its name, from its own fixed list, and doesn't compare the files inside it with the lockfile.";

    /// A comparison key for a Windows path: `\\?\` stripped, `/` as `\`, lowercase, no trailing
    /// separator.
    pub(crate) fn path_key(path: &Path) -> String {
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\UNC\").map_or_else(
            || text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
            |unc| format!(r"\\{unc}"),
        );
        text.replace('/', "\\")
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string()
    }

    /// `key` is `folder` itself or lies below it (both [`path_key`]s).
    pub(crate) fn at_or_inside(key: &str, folder: &str) -> bool {
        key == folder
            || (key.len() > folder.len()
                && key.starts_with(folder)
                && key.as_bytes()[folder.len()] == b'\\')
    }

    /// A package or build folder whose tool Code Hangar knows, picked by the folder's exact name
    /// from this fixed list (the scan keeps each as one item). The name itself never reaches the
    /// facts: only the tool family, or the tools whose lockfile was found, do.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum ToolFolder {
        /// `node_modules`: npm, Yarn, pnpm or Bun install it from package.json and a lockfile.
        JavaScriptPackages,
        /// `.venv` or `venv`: a Python environment, installed from pyproject.toml,
        /// requirements.txt or a Pipfile.
        PythonEnvironment,
        /// `target`: Cargo's build folder, only with Cargo.toml next to it (other build tools,
        /// such as Maven, use the name too).
        CargoBuild,
    }

    impl ToolFolder {
        /// The tool folder a folder's own name (the last part of its path) names, if any.
        pub(crate) fn of(name: &str) -> Option<Self> {
            match name.to_ascii_lowercase().as_str() {
                "node_modules" => Some(Self::JavaScriptPackages),
                ".venv" | "venv" => Some(Self::PythonEnvironment),
                "target" => Some(Self::CargoBuild),
                _ => None,
            }
        }

        /// The ecosystem, when no lockfile names the tool.
        fn family(self) -> &'static str {
            match self {
                Self::JavaScriptPackages => "JavaScript packages",
                Self::PythonEnvironment => "Python packages",
                Self::CargoBuild => "Cargo",
            }
        }

        /// The manifests the tool rebuilds the folder from.
        fn manifests(self) -> &'static [&'static str] {
            match self {
                Self::JavaScriptPackages => &["package.json"],
                Self::PythonEnvironment => &["pyproject.toml", "requirements.txt", "Pipfile"],
                Self::CargoBuild => &["Cargo.toml"],
            }
        }

        /// Each lockfile, the manifest it goes with, and the tool that writes it. A lockfile
        /// counts only next to its own manifest.
        fn lockfiles(self) -> &'static [(&'static str, &'static str, &'static str)] {
            match self {
                Self::JavaScriptPackages => &[
                    ("package-lock.json", "package.json", "npm"),
                    ("npm-shrinkwrap.json", "package.json", "npm"),
                    ("yarn.lock", "package.json", "Yarn"),
                    ("pnpm-lock.yaml", "package.json", "pnpm"),
                    ("bun.lockb", "package.json", "Bun"),
                    ("bun.lock", "package.json", "Bun"),
                ],
                Self::PythonEnvironment => &[
                    ("poetry.lock", "pyproject.toml", "Poetry"),
                    ("uv.lock", "pyproject.toml", "uv"),
                    ("pdm.lock", "pyproject.toml", "PDM"),
                    ("Pipfile.lock", "Pipfile", "Pipenv"),
                ],
                Self::CargoBuild => &[("Cargo.lock", "Cargo.toml", "Cargo")],
            }
        }
    }

    /// What the folder holding a package or build folder has for its tool to rebuild it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum RebuildFiles {
        /// A manifest and a lockfile that goes with it: the tools whose lockfile is there.
        ManifestAndLockfile(Vec<&'static str>),
        /// A manifest, and no lockfile that goes with it.
        ManifestOnly,
        /// A manifest, and Code Hangar couldn't check whether a lockfile goes with it.
        ManifestLockfileUnknown,
        /// No manifest of the tool.
        NoManifest,
        /// Code Hangar couldn't check whether a manifest of the tool is there.
        ManifestUnknown,
    }

    /// Which of the tool's own fixed file names are next to the folder (`presence` reads one
    /// name in the folder that holds it, without following links). A name that couldn't be
    /// checked is never "no manifest" or "no lockfile". `None` when that can't tell the folder
    /// apart: a `target` folder without Cargo.toml.
    pub(crate) fn rebuild_files(
        tool: ToolFolder,
        presence: impl Fn(&str) -> Presence,
    ) -> Option<RebuildFiles> {
        let mut manifests: Vec<&str> = Vec::new();
        let mut unchecked = false;
        for name in tool.manifests().iter().copied() {
            match presence(name) {
                Presence::Found => manifests.push(name),
                Presence::Absent => {}
                Presence::Unknown => unchecked = true,
            }
        }
        if manifests.is_empty() {
            return (tool != ToolFolder::CargoBuild).then_some(if unchecked {
                RebuildFiles::ManifestUnknown
            } else {
                RebuildFiles::NoManifest
            });
        }
        let mut tools: Vec<&'static str> = Vec::new();
        for &(lockfile, manifest, name) in tool.lockfiles() {
            if !manifests.contains(&manifest) || tools.contains(&name) {
                continue;
            }
            match presence(lockfile) {
                Presence::Found => tools.push(name),
                Presence::Absent => {}
                Presence::Unknown => unchecked = true,
            }
        }
        Some(if !tools.is_empty() {
            RebuildFiles::ManifestAndLockfile(tools)
        } else if unchecked {
            RebuildFiles::ManifestLockfileUnknown
        } else {
            RebuildFiles::ManifestOnly
        })
    }

    /// One package or build folder of the list, as checked just now.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct ToolFolderCheck {
        pub tool: ToolFolder,
        pub files: RebuildFiles,
        /// Its manifest and lockfile lie inside the folder being cleaned, so the delete may take
        /// them too.
        pub inside_list: bool,
        /// It is the folder being cleaned itself.
        pub is_target: bool,
        /// How many files of the list are inside it.
        pub list_files: u64,
    }

    fn tool_names(tools: &[&str]) -> String {
        match tools {
            [] => String::new(),
            [one] => (*one).to_string(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }

    fn rebuild_sentence(folder: &ToolFolderCheck, count: u64) -> String {
        let object = match (folder.is_target, count) {
            (true, _) => "the folder being cleaned".to_string(),
            (false, 1) => "the package or build folder included in this list".to_string(),
            (false, n) => format!("the {n} package or build folders included in this list"),
        };
        let one = count == 1 || folder.is_target;
        let (its, tool, uses, it) = if one {
            ("its", "package tool", "uses", "it")
        } else {
            ("their", "package tools", "use", "they")
        };
        let (manifest, lockfile) = if one {
            ("manifest", "lockfile")
        } else {
            ("manifests", "lockfiles")
        };
        let family = folder.tool.family();
        match (&folder.files, folder.inside_list) {
            (RebuildFiles::ManifestAndLockfile(tools), false) => format!(
                "The project has the {manifest} and the {lockfile} {its} {tool} {uses} to rebuild {object} (ecosystem: {}).",
                tool_names(tools)
            ),
            (RebuildFiles::ManifestAndLockfile(tools), true) => format!(
                "The {manifest} and the {lockfile} {its} {tool} {uses} to rebuild {object} are inside the folder being cleaned, so this delete may remove them too (ecosystem: {}).",
                tool_names(tools)
            ),
            (RebuildFiles::ManifestOnly, false) => format!(
                "The project has the {manifest} {its} {tool} {uses} to rebuild {object}, but no lockfile, so a rebuild may pick different versions (ecosystem: {family})."
            ),
            (RebuildFiles::ManifestOnly, true) => format!(
                "The {manifest} {its} {tool} {uses} to rebuild {object} {} inside the folder being cleaned, so this delete may remove {} too, and there is no lockfile, so a rebuild may pick different versions (ecosystem: {family}).",
                if one { "is" } else { "are" },
                if one { "it" } else { "them" }
            ),
            (RebuildFiles::ManifestLockfileUnknown, false) => format!(
                "The project has the {manifest} {its} {tool} {uses} to rebuild {object}, but Code Hangar couldn't check whether it has the {lockfile} too (ecosystem: {family})."
            ),
            (RebuildFiles::ManifestLockfileUnknown, true) => format!(
                "The {manifest} {its} {tool} {uses} to rebuild {object} {} inside the folder being cleaned, so this delete may remove {} too, and Code Hangar couldn't check whether there {} (ecosystem: {family}).",
                if one { "is" } else { "are" },
                if one { "it" } else { "them" },
                if one { "is a lockfile" } else { "are lockfiles" }
            ),
            (RebuildFiles::NoManifest, _) => format!(
                "The project has no {manifest} {its} {tool} {uses} to rebuild {object}, so Code Hangar can't tell how {it} would be rebuilt (ecosystem: {family})."
            ),
            (RebuildFiles::ManifestUnknown, _) => format!(
                "Code Hangar couldn't check whether the project has the {manifest} {its} {tool} {uses} to rebuild {object}, so it can't tell how {it} would be rebuilt (ecosystem: {family})."
            ),
        }
    }

    /// The REBUILD fact of a link hold question, in fixed words: for the package or build
    /// folders of the list, whether the project has the manifest and the lockfile their tool
    /// rebuilds them from (only its fixed file names were looked for, next to each folder),
    /// and, when the folder being cleaned isn't one of them, how many of the list's
    /// `list_files` are inside them. `None` when the list has no such folder.
    pub(crate) fn rebuild_fact(
        folders: &[ToolFolderCheck],
        list_files: u64,
    ) -> Option<EvidenceFact> {
        if folders.is_empty() {
            return None;
        }
        // One sentence per result; folders with the same result are counted together.
        let mut groups: Vec<(&ToolFolderCheck, u64)> = Vec::new();
        for folder in folders {
            match groups.iter_mut().find(|(first, _)| {
                !first.is_target
                    && !folder.is_target
                    && first.tool == folder.tool
                    && first.files == folder.files
                    && first.inside_list == folder.inside_list
            }) {
                Some((_, count)) => *count += 1,
                None => groups.push((folder, 1)),
            }
        }
        let mut sentences: Vec<String> = groups
            .iter()
            .map(|(folder, count)| rebuild_sentence(folder, *count))
            .collect();
        if !folders.iter().any(|folder| folder.is_target) && list_files > 0 {
            let inside = folders
                .iter()
                .map(|folder| folder.list_files)
                .sum::<u64>()
                .min(list_files);
            let place = if folders.len() == 1 {
                "that folder"
            } else {
                "those folders"
            };
            sentences.push(if inside == list_files {
                format!("Every file in this list is inside {place}.")
            } else {
                let rest = list_files - inside;
                format!(
                    "{inside} of the {list_files} files in this list {} inside {place}; Code Hangar can't tell how the other {} would be rebuilt.",
                    if inside == 1 { "is" } else { "are" },
                    if rest == 1 {
                        "file".to_string()
                    } else {
                        format!("{rest} files")
                    }
                )
            });
        }
        Some(fact(
            "rebuild",
            "the package tool's own files next to each package or build folder, checked just now (names not sent)",
            sentences.join(" "),
        ))
    }

    /// The rebuild fact covers the whole list: every package or build folder in it has, outside
    /// the folder being cleaned, the manifest and a lockfile its tool rebuilds it from, and every
    /// file of the list is inside such a folder.
    pub(crate) fn rebuild_established(folders: &[ToolFolderCheck], list_files: u64) -> bool {
        let inside: u64 = folders.iter().map(|folder| folder.list_files).sum();
        !folders.is_empty()
            && folders.iter().all(|folder| {
                matches!(folder.files, RebuildFiles::ManifestAndLockfile(_)) && !folder.inside_list
            })
            && (folders.iter().any(|folder| folder.is_target) || inside >= list_files)
    }

    // ---- A delete's own list --------------------------------------------------------------
    //
    // A question about a delete whose list includes folders the scan keeps as one item (and
    // every question about a link hold) describes the list the delete check gathers, files
    // found in those folders now included, instead of Code Hangar's scan record alone, which
    // could say "It holds 0 files in 0 folders." next to "5 files, listed now".

    const LIST_SOURCE: &str = "the files in this list, checked just now (metadata only)";
    const LIST_SOURCE_PARTIAL: &str =
        "the files in this list that could be checked just now (metadata only; some couldn't be)";

    /// A delete's list in counts: the files it would take and the files that stay.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct ListCounts {
        /// The files the delete would take, and their size.
        pub taken_files: u64,
        pub taken_bytes: u64,
        /// Private or protected files that stay.
        pub private_or_protected: u64,
        /// Files with more than one name (hard links) that stay: the delete never takes one.
        pub multi_name: u64,
        /// Other files that stay: shared, or kept because a link points to them.
        pub other_staying: u64,
        /// The folders inside the folder being cleaned that hold any of these files.
        pub folders: u64,
        /// Folders the scan keeps as one item that stay unlisted: of what's inside them, only
        /// what Code Hangar's scan recorded is counted (normally nothing).
        pub uncounted_folders: u64,
    }

    /// How many folders strictly inside `target` hold one of `files`, directly or deeper, the
    /// way File Explorer counts a folder's contents (`src\a\b\x.txt` counts three).
    pub(crate) fn folders_holding<'a>(
        target: &Path,
        files: impl IntoIterator<Item = &'a Path>,
    ) -> u64 {
        let target_key = path_key(target);
        let mut folders = std::collections::BTreeSet::new();
        for file in files {
            let mut folder = file.parent();
            while let Some(dir) = folder {
                let key = path_key(dir);
                if key == target_key || !at_or_inside(&key, &target_key) || !folders.insert(key) {
                    break;
                }
                folder = dir.parent();
            }
        }
        folders.len() as u64
    }

    /// The facts about what the list holds, all from the same list so they agree: the
    /// inventory (what the delete would take, what stays), how many files and folders, and,
    /// for a folder, its source-code files and last changes (`files`: every file of the list,
    /// taken or staying). `complete` is false when some of it couldn't be checked, which the
    /// facts' source then says.
    pub(crate) fn list_facts(
        kind: &str,
        counts: &ListCounts,
        files: &[MemberFile],
        shared_objects: u64,
        affected_references: u64,
        complete: bool,
        now_unix: i64,
    ) -> Vec<EvidenceFact> {
        let source = if complete {
            LIST_SOURCE
        } else {
            LIST_SOURCE_PARTIAL
        };
        let other = if counts.other_staying > 0 {
            format!(
                " Other files that stay (shared, or kept because a link points to them): {}.",
                counts.other_staying
            )
        } else {
            String::new()
        };
        let multi_name = if counts.multi_name > 0 {
            format!(
                " Files with more than one name (hard links) that stay: {}.",
                counts.multi_name
            )
        } else {
            String::new()
        };
        let mut facts = vec![fact(
            "inventory",
            source,
            format!(
                "Target kind: {}. Files the delete would take: {} ({}). Private or protected files that stay: {}.{other}{multi_name} Known shared objects: {shared_objects}. Known affected references: {affected_references}.",
                bounded_label(kind),
                plural(counts.taken_files, "file", "files"),
                size_text(counts.taken_bytes),
                counts.private_or_protected,
            ),
        )];
        // A single file has nothing inside it to count.
        if kind == "file" {
            return facts;
        }
        let held = counts.taken_files
            + counts.private_or_protected
            + counts.multi_name
            + counts.other_staying;
        let uncounted = match counts.uncounted_folders {
            0 => String::new(),
            1 => " Inside the folder the scan keeps as one item that stays, only what Code Hangar's scan recorded is counted.".into(),
            n => format!(" Inside the {n} folders the scan keeps as one item that stay, only what Code Hangar's scan recorded is counted."),
        };
        facts.push(fact(
            "contents",
            source,
            format!(
                "It holds {} in {}.{uncounted}",
                plural(held, "file", "files"),
                plural(counts.folders, "folder", "folders")
            ),
        ));
        facts.extend(member_facts_from(files, source, now_unix));
        facts
    }

    /// Put the list's facts in place of the scan record's: `inventory` where it was, the others
    /// where the first of them was (or at the end). The facts they replace are removed.
    pub(crate) fn splice_list_facts(facts: &mut Vec<EvidenceFact>, list: Vec<EvidenceFact>) {
        const MEMBER_IDS: [&str; 4] = ["contents", "files-inside", "source-files", "last-changes"];
        let (inventory, mut members): (Vec<_>, Vec<_>) =
            list.into_iter().partition(|fact| fact.id == "inventory");
        let mut inventory = inventory.into_iter().next();
        let mut out = Vec::with_capacity(facts.len() + members.len());
        for old in facts.drain(..) {
            if old.id == "inventory" {
                out.extend(inventory.take());
            } else if MEMBER_IDS.contains(&old.id.as_str()) {
                out.append(&mut members);
            } else {
                out.push(old);
            }
        }
        out.extend(inventory);
        out.append(&mut members);
        *facts = out;
    }

    /// What Code Hangar's own link index (the relations "Files with no known links" reads)
    /// says about the folder being cleaned.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct LinkIndexFacts {
        /// Both of the project's link families (Markdown links, workflow model references) are
        /// built and ready.
        pub complete: bool,
        /// How many of the project's files outside the folder being cleaned link into it.
        pub files_linking_in: u64,
    }

    /// The REFERENCES fact of a link hold question, in fixed words and one count. The index
    /// reads only the project's docs and workflow files as the last scan found them, so even
    /// when both of its families are ready it is never called complete;
    /// the question keeps [`REFERENCES_INDEX_SCOPE`] as a limitation too.
    pub(crate) fn references_fact(index: LinkIndexFacts, whole_project: bool) -> EvidenceFact {
        let files = plural(index.files_linking_in, "file", "files");
        let link = if index.files_linking_in == 1 {
            "links"
        } else {
            "link"
        };
        let text = match (whole_project, index.complete) {
            (false, true) => format!(
                "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found {files} outside the folder being cleaned that {link} by path to something in it. It doesn't read program imports."
            ),
            (false, false) => format!(
                "Code Hangar's link index for this project (project docs and workflow files only) isn't complete, so it may be missing links: so far it found {files} outside the folder being cleaned that {link} by path to something in it. It doesn't read program imports."
            ),
            (true, true) => "The folder being cleaned is the whole project, so Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), has no file outside it. It doesn't read program imports.".into(),
            (true, false) => "The folder being cleaned is the whole project, and Code Hangar's link index for this project (project docs and workflow files only) isn't complete. It doesn't read program imports.".into(),
        };
        fact(
            "references",
            "Code Hangar's link index (links in the project's docs and model references in workflow files)",
            text,
        )
    }

    /// One link of Code Hangar's link index, as the references fact reads it.
    #[derive(Clone, Debug)]
    pub(crate) enum IndexLink {
        /// A link the index matched to a file or folder: the file it is in (node id and
        /// absolute path) and what it names (absolute path).
        Matched {
            source: i64,
            source_path: String,
            target_path: String,
        },
        /// A Markdown link the index couldn't match to a file it holds: the file it is in (node
        /// id, absolute path and project-relative path) and the link's own text.
        Unmatched {
            source: i64,
            source_path: String,
            source_relative: String,
            text: String,
        },
    }

    /// How many files outside the folder being cleaned (`target`) link by path into it. A link
    /// the index matched counts when what it names is at or below `target`. A Markdown link it
    /// couldn't match counts when its path lands in one of `unindexed`: the ticked folders the
    /// scan keeps as one item, whose files the index never holds (so a link to one of them is
    /// always unmatched).
    pub(crate) fn files_linking_in(
        target: &Path,
        project_root: &Path,
        unindexed: &[PathBuf],
        links: &[IndexLink],
    ) -> u64 {
        let target_key = path_key(target);
        let unindexed: Vec<String> = unindexed.iter().map(|folder| path_key(folder)).collect();
        let mut sources = std::collections::BTreeSet::new();
        for link in links {
            let (source, source_path, inside) = match link {
                IndexLink::Matched {
                    source,
                    source_path,
                    target_path,
                } => (
                    source,
                    source_path,
                    at_or_inside(&path_key(Path::new(target_path)), &target_key),
                ),
                IndexLink::Unmatched {
                    source,
                    source_path,
                    source_relative,
                    text,
                } => (
                    source,
                    source_path,
                    // A link the index couldn't match still counts when its own text
                    // points into the target or into a folder that isn't indexed:
                    // it is still a link.
                    linked_path(project_root, source_relative, text).is_some_and(|path| {
                        let key = path_key(&path);
                        at_or_inside(&key, &target_key)
                            || unindexed.iter().any(|folder| at_or_inside(&key, folder))
                    }),
                ),
            };
            if inside && !at_or_inside(&path_key(Path::new(source_path)), &target_key) {
                sources.insert(*source);
            }
        }
        sources.len() as u64
    }

    /// Where a Markdown link's own text points, resolved the way the link index resolves it
    /// (hangar-db `resolve_relative_path`: relative to the linking file's folder, or to the
    /// project root when it starts with a slash), plus a drive path written in full. `None` for
    /// a web address, a text that can't be decoded, or a path above the project root.
    pub(crate) fn linked_path(
        project_root: &Path,
        source_relative: &str,
        text: &str,
    ) -> Option<PathBuf> {
        let text = text.split('#').next().unwrap_or(text).trim();
        let lower = text.to_ascii_lowercase();
        if text.is_empty()
            || ["http://", "https://", "//", "data:"]
                .iter()
                .any(|scheme| lower.starts_with(scheme))
        {
            return None;
        }
        let decoded = percent_decode(text)?;
        let decoded = if decoded.to_ascii_lowercase().starts_with("file:///") {
            decoded["file:///".len()..].to_string()
        } else {
            decoded
        };
        let normalized = hangar_core::normalize_path(&decoded);
        let bytes = normalized.as_bytes();
        if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'/')
        {
            return Some(PathBuf::from(normalized.replace('/', "\\")));
        }
        let mut parts: Vec<String> = if normalized.starts_with('/') {
            Vec::new()
        } else {
            let from = hangar_core::normalize_path(source_relative);
            from.rsplit_once('/')
                .map(|(folder, _)| {
                    folder
                        .split('/')
                        .filter(|part| !part.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        for part in normalized.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                part => parts.push(part.to_string()),
            }
        }
        (!parts.is_empty()).then(|| {
            parts
                .iter()
                .fold(project_root.to_path_buf(), |path, part| path.join(part))
        })
    }

    fn percent_decode(value: &str) -> Option<String> {
        let bytes = value.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' {
                let high = (*bytes.get(index + 1)? as char).to_digit(16)?;
                let low = (*bytes.get(index + 2)? as char).to_digit(16)?;
                decoded.push((high * 16 + low) as u8);
                index += 3;
            } else {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
        String::from_utf8(decoded).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn files(entries: &[(&str, Option<i64>)]) -> Vec<MemberFile> {
            entries
                .iter()
                .map(|(name, modified_unix)| MemberFile {
                    name: (*name).into(),
                    modified_unix: *modified_unix,
                })
                .collect()
        }

        #[test]
        fn build_output_without_sources_written_together() {
            let now = 1_800_000_000;
            let built = now - 90 * 24 * 60 * 60;
            let facts = member_facts(
                &files(&[
                    ("libfoo.rlib", Some(built)),
                    ("foo.d", Some(built + 60)),
                    ("app.exe", Some(built + 120)),
                ]),
                true,
                now,
            );
            assert_eq!(facts[0].id, "source-files");
            assert!(facts[0].text.starts_with("Contains source-code files: no."));
            assert_eq!(facts[1].id, "last-changes");
            assert!(facts[1].text.contains("no file was changed after that"));
            assert!(facts[1].text.ends_with("more than 30 days ago."));
        }

        #[test]
        fn edited_sources_are_reported_with_fixed_extensions_only() {
            let now = 1_800_000_000;
            let facts = member_facts(
                &files(&[
                    ("main.rs", Some(now - 400 * 24 * 60 * 60)),
                    ("lib.rs", Some(now - 3600 * 3)),
                    ("My Secret Plan.docx", Some(now - 60)),
                    ("notes", None),
                ]),
                false,
                now,
            );
            assert_eq!(
                facts[0].text,
                "Contains source-code files: yes, 2 of its 4 files (most common: .rs (2))."
            );
            assert!(facts[0].source.contains("some couldn't be"));
            assert!(facts[1].text.contains("some files were changed after"));
            assert!(facts[1].text.contains("within the last day"));
            for fact in &facts {
                assert!(!fact.text.contains("Secret"), "{}", fact.text);
                assert!(!fact.text.contains("docx"), "{}", fact.text);
            }
            assert_eq!(
                member_facts(&[], true, now)[0].text,
                "No files were found inside."
            );
        }

        #[test]
        fn folder_kind_is_a_fixed_sentence_and_never_the_name() {
            let facts = [
                folder_kind_fact("directory", "node_modules"),
                folder_kind_fact("directory", "Target"),
                folder_kind_fact("directory", ".venv"),
            ];
            for fact in facts.iter().flatten() {
                assert!(fact.source.contains("untrusted"));
                assert!(!fact.text.to_lowercase().contains("node_modules"));
            }
            assert!(facts.iter().all(Option::is_some));
            assert!(folder_kind_fact("file", "node_modules").is_none());
            assert!(folder_kind_fact("directory", "Private Photos").is_none());
        }

        fn reader<'a>(
            files: &'a [(&'static str, Option<&'static str>)],
        ) -> impl Fn(&Path) -> Option<Result<String, ()>> + 'a {
            move |path: &Path| {
                files.iter().find_map(|(at, text)| {
                    (Path::new(at) == path).then(|| text.map(str::to_string).ok_or(()))
                })
            }
        }

        #[test]
        fn gitignore_lines_are_matched_conservatively() {
            let root = Path::new(r"C:\p");
            let target = Path::new(r"C:\p\web\node_modules");
            let status = |files: &[(&'static str, Option<&'static str>)]| {
                gitignore_status(root, target, true, reader(files))
            };
            assert_eq!(status(&[]), GitignoreStatus::NoFile);
            for listed in [
                "node_modules/",
                "node_modules",
                "/web/node_modules",
                "**/node_modules",
                "web/",
                "node_*",
                "# comment\n\nnode_modules/",
            ] {
                assert_eq!(
                    status(&[(r"C:\p\.gitignore", Some(listed))]),
                    GitignoreStatus::Listed,
                    "{listed}"
                );
            }
            for not_listed in ["/node_modules", "dist/", "*.log", "web/node_modules/cache"] {
                assert_eq!(
                    status(&[(r"C:\p\.gitignore", Some(not_listed))]),
                    GitignoreStatus::NotListed,
                    "{not_listed}"
                );
            }
            // A nested .gitignore applies below its own folder.
            assert_eq!(
                status(&[(r"C:\p\web\.gitignore", Some("/node_modules"))]),
                GitignoreStatus::Listed
            );
            // Patterns this doesn't check, a negation, or an unreadable file are never guessed.
            assert_eq!(
                status(&[(r"C:\p\.gitignore", Some("[nN]ode_modules"))]),
                GitignoreStatus::Unknown
            );
            assert_eq!(
                status(&[(
                    r"C:\p\.gitignore",
                    Some("node_modules/\n!node_modules/keep")
                )]),
                GitignoreStatus::Unknown
            );
            assert_eq!(
                status(&[(r"C:\p\.gitignore", None)]),
                GitignoreStatus::Unknown
            );
            // A file pattern with a trailing slash never matches a file.
            assert_eq!(
                gitignore_status(
                    root,
                    Path::new(r"C:\p\build.log"),
                    false,
                    reader(&[(r"C:\p\.gitignore", Some("build.log/"))])
                ),
                GitignoreStatus::NotListed
            );
            // Outside the project: nothing is read.
            assert_eq!(
                gitignore_status(root, Path::new(r"C:\other\x"), true, |_| panic!("read")),
                GitignoreStatus::Unknown
            );
        }

        #[test]
        fn recreate_files_are_fixed_names_next_to_it_or_at_the_root() {
            let root = Path::new(r"C:\p");
            let present = [
                r"C:\p\Cargo.lock",
                r"C:\p\web\package-lock.json",
                r"C:\p\web\package.json",
            ];
            let exists = |path: &Path| {
                if present.iter().any(|at| Path::new(at) == path) {
                    Presence::Found
                } else {
                    Presence::Absent
                }
            };
            assert_eq!(
                recreate_files_present(root, Path::new(r"C:\p\web\node_modules"), exists),
                (
                    vec!["package-lock.json", "package.json", "Cargo.lock"],
                    false
                )
            );
            assert_eq!(
                recreate_files_present(root, Path::new(r"C:\p\target"), exists),
                (vec!["Cargo.lock"], false)
            );
            let facts = project_marker_facts(GitignoreStatus::Unknown, &[], false);
            assert_eq!(facts.len(), 1);
            assert!(facts[0].text.starts_with("No lockfile or manifest"));
            let facts = project_marker_facts(GitignoreStatus::Listed, &["Cargo.lock"], true);
            assert!(facts[0].text.contains(".gitignore lists it"));
            assert!(facts[1].text.ends_with("present: Cargo.lock."));
            for fact in facts {
                assert!(!fact.text.contains(r"C:\"));
            }
        }

        /// A name that couldn't be checked is never stated as
        /// missing. Nothing found and something unchecked says it couldn't be checked.
        #[test]
        fn a_name_that_couldnt_be_checked_is_never_said_to_be_missing() {
            let root = Path::new(r"C:\p");
            let unknown_root = |path: &Path| {
                if path.parent() == Some(root) {
                    Presence::Unknown
                } else {
                    Presence::Absent
                }
            };
            let (present, unchecked) =
                recreate_files_present(root, Path::new(r"C:\p\web\node_modules"), unknown_root);
            assert!(present.is_empty() && unchecked);
            let facts = project_marker_facts(GitignoreStatus::Unknown, &present, unchecked);
            assert_eq!(
                facts[0].text,
                "Code Hangar couldn't check whether a lockfile or manifest that tools use to download or rebuild such folders is next to it or at the project root."
            );
            assert_eq!(
                project_root_manifest_fact(&[], true).text,
                "Code Hangar couldn't check whether there is a lockfile or manifest (such as package.json or Cargo.toml) at the project root."
            );
            assert!(project_root_manifest_fact(&[], false)
                .text
                .starts_with("No lockfile or manifest"));
            // One found elsewhere is still stated as present.
            let (present, _) =
                recreate_files_present(root, Path::new(r"C:\p\web\node_modules"), |path: &Path| {
                    if path == Path::new(r"C:\p\web\package.json") {
                        Presence::Found
                    } else {
                        unknown_root(path)
                    }
                });
            assert_eq!(present, vec!["package.json"]);
        }

        /// Only a provable "not found" is absent. A name
        /// behind a link on the way, or a name that is itself a link, couldn't be checked.
        #[cfg(windows)]
        #[test]
        fn presence_is_absent_only_when_provably_not_found() {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("ch-presence-{}-{nonce}", std::process::id()));
            let project = root.join("project");
            std::fs::create_dir_all(project.join("empty")).unwrap();
            std::fs::write(project.join("package.json"), "{}").unwrap();
            let junction = |link: &Path, target: &Path| {
                let status = std::process::Command::new("cmd.exe")
                    .args(["/d", "/c", "mklink", "/J"])
                    .arg(link)
                    .arg(target)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(status.success());
            };
            let through = root.join("through");
            junction(&through, &project);
            junction(&project.join("Cargo.toml"), &project.join("empty"));
            assert_eq!(presence_now(&project.join("package.json")), Presence::Found);
            assert_eq!(presence_now(&project.join("yarn.lock")), Presence::Absent);
            // Behind a link on the way: it is there, but Code Hangar doesn't look through links.
            assert_eq!(
                presence_now(&through.join("package.json")),
                Presence::Unknown
            );
            assert_eq!(presence_now(&through.join("yarn.lock")), Presence::Unknown);
            // A link with the manifest's name isn't a manifest Code Hangar can vouch for.
            assert_eq!(presence_now(&project.join("Cargo.toml")), Presence::Unknown);
            // Not on this PC: never read.
            assert_eq!(
                presence_now(Path::new(r"\\server\share\package.json")),
                Presence::Unknown
            );
            std::fs::remove_dir(project.join("Cargo.toml")).unwrap();
            std::fs::remove_dir(&through).unwrap();
            std::fs::remove_dir_all(root).unwrap();
        }

        fn found(names: &'static [&'static str]) -> impl Fn(&str) -> Presence {
            move |name: &str| {
                let names: &[&str] = names;
                if names.contains(&name) {
                    Presence::Found
                } else {
                    Presence::Absent
                }
            }
        }

        /// `found`, and every name in `unknown` couldn't be checked.
        fn found_unknown(
            names: &'static [&'static str],
            unknown: &'static [&'static str],
        ) -> impl Fn(&str) -> Presence {
            move |name: &str| {
                let unknown: &[&str] = unknown;
                if unknown.contains(&name) {
                    Presence::Unknown
                } else {
                    found(names)(name)
                }
            }
        }

        /// The tool folder comes from Code Hangar's own fixed list, and a lockfile counts only
        /// next to the manifest it goes with.
        #[test]
        fn a_lockfile_counts_only_next_to_its_own_manifest() {
            use RebuildFiles::*;
            for (name, tool) in [
                ("node_modules", Some(ToolFolder::JavaScriptPackages)),
                ("Node_Modules", Some(ToolFolder::JavaScriptPackages)),
                (".venv", Some(ToolFolder::PythonEnvironment)),
                ("venv", Some(ToolFolder::PythonEnvironment)),
                ("target", Some(ToolFolder::CargoBuild)),
                ("dist", None),
                ("vendor", None),
                ("build", None),
                (".git", None),
                ("node_modules (copy)", None),
            ] {
                assert_eq!(ToolFolder::of(name), tool, "{name}");
            }
            let js = ToolFolder::JavaScriptPackages;
            assert_eq!(rebuild_files(js, found(&[])), Some(NoManifest));
            assert_eq!(
                rebuild_files(js, found(&["package-lock.json"])),
                Some(NoManifest)
            );
            assert_eq!(
                rebuild_files(js, found(&["package.json"])),
                Some(ManifestOnly)
            );
            assert_eq!(
                rebuild_files(js, found(&["package.json", "package-lock.json"])),
                Some(ManifestAndLockfile(vec!["npm"]))
            );
            assert_eq!(
                rebuild_files(
                    js,
                    found(&[
                        "package.json",
                        "yarn.lock",
                        "npm-shrinkwrap.json",
                        "bun.lock",
                        "bun.lockb"
                    ])
                ),
                Some(ManifestAndLockfile(vec!["npm", "Yarn", "Bun"]))
            );
            let python = ToolFolder::PythonEnvironment;
            assert_eq!(
                rebuild_files(python, found(&["requirements.txt"])),
                Some(ManifestOnly)
            );
            // uv.lock goes with pyproject.toml, and Pipfile.lock with a Pipfile.
            assert_eq!(
                rebuild_files(
                    python,
                    found(&["requirements.txt", "uv.lock", "Pipfile.lock"])
                ),
                Some(ManifestOnly)
            );
            assert_eq!(
                rebuild_files(python, found(&["pyproject.toml", "uv.lock"])),
                Some(ManifestAndLockfile(vec!["uv"]))
            );
            assert_eq!(
                rebuild_files(python, found(&["Pipfile", "Pipfile.lock"])),
                Some(ManifestAndLockfile(vec!["Pipenv"]))
            );
            // A target folder is Cargo's only with Cargo.toml next to it.
            let cargo = ToolFolder::CargoBuild;
            assert_eq!(rebuild_files(cargo, found(&[])), None);
            assert_eq!(
                rebuild_files(cargo, found(&["Cargo.lock", "pom.xml"])),
                None
            );
            assert_eq!(
                rebuild_files(cargo, found(&["Cargo.toml"])),
                Some(ManifestOnly)
            );
            assert_eq!(
                rebuild_files(cargo, found(&["Cargo.toml", "Cargo.lock"])),
                Some(ManifestAndLockfile(vec!["Cargo"]))
            );
            // A name that couldn't be checked is never "no
            // manifest" or "no lockfile".
            assert_eq!(
                rebuild_files(js, found_unknown(&[], &["package.json"])),
                Some(ManifestUnknown)
            );
            assert_eq!(
                rebuild_files(js, found_unknown(&["package.json"], &["package-lock.json"])),
                Some(ManifestLockfileUnknown)
            );
            // One lockfile found is still found, whatever else couldn't be checked.
            assert_eq!(
                rebuild_files(
                    js,
                    found_unknown(&["package.json", "yarn.lock"], &["package-lock.json"])
                ),
                Some(ManifestAndLockfile(vec!["Yarn"]))
            );
            // pyproject.toml couldn't be checked: uv.lock may go with it.
            assert_eq!(
                rebuild_files(
                    python,
                    found_unknown(&["requirements.txt"], &["pyproject.toml"])
                ),
                Some(ManifestLockfileUnknown)
            );
            // A target folder whose Cargo.toml couldn't be checked isn't told apart either.
            assert_eq!(
                rebuild_files(cargo, found_unknown(&[], &["Cargo.toml"])),
                None
            );
            assert_eq!(
                rebuild_files(cargo, found_unknown(&["Cargo.toml"], &["Cargo.lock"])),
                Some(ManifestLockfileUnknown)
            );
        }

        fn check(
            tool: ToolFolder,
            files: RebuildFiles,
            inside_list: bool,
            is_target: bool,
            list_files: u64,
        ) -> ToolFolderCheck {
            ToolFolderCheck {
                tool,
                files,
                inside_list,
                is_target,
                list_files,
            }
        }

        /// The rebuild fact in fixed words: what was found and where, and how much of the list
        /// it covers; never a folder's or a file's name.
        #[test]
        fn the_rebuild_fact_says_what_was_found_and_never_a_name() {
            use RebuildFiles::*;
            let js = ToolFolder::JavaScriptPackages;
            let npm = || ManifestAndLockfile(vec!["npm"]);
            let text = |folders: &[ToolFolderCheck], list_files: u64| {
                rebuild_fact(folders, list_files).unwrap().text
            };
            assert!(rebuild_fact(&[], 3).is_none());
            let cases = [
                (
                    text(&[check(js, npm(), false, true, 10)], 10),
                    "The project has the manifest and the lockfile its package tool uses to rebuild the folder being cleaned (ecosystem: npm).",
                ),
                (
                    text(&[check(js, ManifestOnly, false, true, 10)], 10),
                    "The project has the manifest its package tool uses to rebuild the folder being cleaned, but no lockfile, so a rebuild may pick different versions (ecosystem: JavaScript packages).",
                ),
                (
                    text(&[check(ToolFolder::PythonEnvironment, NoManifest, false, true, 4)], 4),
                    "The project has no manifest its package tool uses to rebuild the folder being cleaned, so Code Hangar can't tell how it would be rebuilt (ecosystem: Python packages).",
                ),
                (
                    text(&[check(js, npm(), true, false, 10)], 12),
                    "The manifest and the lockfile its package tool uses to rebuild the package or build folder included in this list are inside the folder being cleaned, so this delete may remove them too (ecosystem: npm). 10 of the 12 files in this list are inside that folder; Code Hangar can't tell how the other 2 files would be rebuilt.",
                ),
                (
                    text(&[check(js, ManifestOnly, true, false, 5)], 6),
                    "The manifest its package tool uses to rebuild the package or build folder included in this list is inside the folder being cleaned, so this delete may remove it too, and there is no lockfile, so a rebuild may pick different versions (ecosystem: JavaScript packages). 5 of the 6 files in this list are inside that folder; Code Hangar can't tell how the other file would be rebuilt.",
                ),
                (
                    text(
                        &[
                            check(ToolFolder::CargoBuild, ManifestAndLockfile(vec!["Cargo"]), false, false, 3),
                            check(ToolFolder::CargoBuild, ManifestAndLockfile(vec!["Cargo"]), false, false, 4),
                        ],
                        7,
                    ),
                    "The project has the manifests and the lockfiles their package tools use to rebuild the 2 package or build folders included in this list (ecosystem: Cargo). Every file in this list is inside those folders.",
                ),
                (
                    text(
                        &[check(js, ManifestAndLockfile(vec!["npm", "Yarn", "pnpm"]), false, false, 2)],
                        2,
                    ),
                    "The project has the manifest and the lockfile its package tool uses to rebuild the package or build folder included in this list (ecosystem: npm, Yarn and pnpm). Every file in this list is inside that folder.",
                ),
                // What couldn't be checked is said so.
                (
                    text(&[check(js, ManifestUnknown, false, true, 10)], 10),
                    "Code Hangar couldn't check whether the project has the manifest its package tool uses to rebuild the folder being cleaned, so it can't tell how it would be rebuilt (ecosystem: JavaScript packages).",
                ),
                (
                    text(&[check(js, ManifestLockfileUnknown, false, true, 10)], 10),
                    "The project has the manifest its package tool uses to rebuild the folder being cleaned, but Code Hangar couldn't check whether it has the lockfile too (ecosystem: JavaScript packages).",
                ),
                (
                    text(
                        &[
                            check(js, ManifestLockfileUnknown, true, false, 3),
                            check(js, ManifestLockfileUnknown, true, false, 3),
                        ],
                        6,
                    ),
                    "The manifests their package tools use to rebuild the 2 package or build folders included in this list are inside the folder being cleaned, so this delete may remove them too, and Code Hangar couldn't check whether there are lockfiles (ecosystem: JavaScript packages). Every file in this list is inside those folders.",
                ),
            ];
            for (text, expected) in &cases {
                assert_eq!(text, expected);
                for name in [
                    "node_modules",
                    "package.json",
                    "package-lock.json",
                    "Cargo.toml",
                    "Cargo.lock",
                    ".venv",
                    "yarn.lock",
                ] {
                    assert!(!text.contains(name), "{name} in {text}");
                }
            }
            let fact = rebuild_fact(&[check(js, npm(), false, true, 1)], 1).unwrap();
            assert_eq!(fact.id, "rebuild");
            assert!(fact.source.contains("names not sent"), "{}", fact.source);
        }

        /// The limitation about folder names goes only when the rebuild fact covers the whole
        /// list: every such folder has, outside the list, its manifest and a lockfile, and
        /// holds every file of the list.
        #[test]
        fn the_rebuild_is_established_only_for_the_whole_list() {
            use RebuildFiles::*;
            let js = ToolFolder::JavaScriptPackages;
            let npm = || ManifestAndLockfile(vec!["npm"]);
            assert!(rebuild_established(
                &[check(js, npm(), false, true, 10)],
                10
            ));
            assert!(rebuild_established(
                &[check(js, npm(), false, false, 10)],
                10
            ));
            assert!(!rebuild_established(&[], 10));
            assert!(!rebuild_established(
                &[check(js, ManifestOnly, false, true, 10)],
                10
            ));
            assert!(!rebuild_established(
                &[check(js, NoManifest, false, true, 10)],
                10
            ));
            for unchecked in [ManifestUnknown, ManifestLockfileUnknown] {
                assert!(!rebuild_established(
                    &[check(js, unchecked, false, true, 10)],
                    10
                ));
            }
            // The manifest and lockfile would be deleted with the list.
            assert!(!rebuild_established(
                &[check(js, npm(), true, false, 10)],
                10
            ));
            // Other files of the list aren't in such a folder.
            assert!(!rebuild_established(
                &[check(js, npm(), false, false, 10)],
                11
            ));
            assert!(!rebuild_established(
                &[
                    check(js, npm(), false, false, 5),
                    check(ToolFolder::PythonEnvironment, ManifestOnly, false, false, 5),
                ],
                10
            ));
        }

        #[test]
        fn the_references_fact_says_what_the_index_reads_and_whether_it_is_complete() {
            let facts = |complete: bool, files: u64, whole: bool| {
                references_fact(
                    LinkIndexFacts {
                        complete,
                        files_linking_in: files,
                    },
                    whole,
                )
            };
            // The index reads only the project's docs and
            // workflow files as the last scan found them, so it is never called complete.
            assert_eq!(
                facts(true, 0, false).text,
                "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 0 files outside the folder being cleaned that link by path to something in it. It doesn't read program imports."
            );
            assert_eq!(
                facts(true, 1, false).text,
                "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 1 file outside the folder being cleaned that links by path to something in it. It doesn't read program imports."
            );
            assert_eq!(
                facts(false, 2, false).text,
                "Code Hangar's link index for this project (project docs and workflow files only) isn't complete, so it may be missing links: so far it found 2 files outside the folder being cleaned that link by path to something in it. It doesn't read program imports."
            );
            assert_eq!(
                facts(true, 0, true).text,
                "The folder being cleaned is the whole project, so Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), has no file outside it. It doesn't read program imports."
            );
            assert_eq!(
                facts(false, 0, true).text,
                "The folder being cleaned is the whole project, and Code Hangar's link index for this project (project docs and workflow files only) isn't complete. It doesn't read program imports."
            );
            for complete in [true, false] {
                for whole in [true, false] {
                    let text = facts(complete, 3, whole).text;
                    assert!(!text.contains("which is complete"), "{text}");
                    assert!(
                        text.contains("project docs and workflow files only"),
                        "{text}"
                    );
                }
            }
            let fact = facts(true, 0, false);
            assert_eq!(fact.id, "references");
            assert!(fact.source.contains("project's docs"), "{}", fact.source);
        }

        #[test]
        fn a_markdown_link_is_placed_the_way_the_link_index_places_it() {
            let root = Path::new(r"C:\p");
            let place = |from: &str, text: &str| linked_path(root, from, text);
            assert_eq!(
                place("docs/a.md", "../img/x.png"),
                Some(PathBuf::from(r"C:\p\img\x.png"))
            );
            assert_eq!(place("a.md", "b.md#top"), Some(PathBuf::from(r"C:\p\b.md")));
            assert_eq!(
                place("docs/a.md", "/node_modules/x/y.md"),
                Some(PathBuf::from(r"C:\p\node_modules\x\y.md"))
            );
            assert_eq!(
                place("docs/a.md", r"sub\c.md"),
                Some(PathBuf::from(r"C:\p\docs\sub\c.md"))
            );
            assert_eq!(
                place("a.md", "sp%20ace.md"),
                Some(PathBuf::from(r"C:\p\sp ace.md"))
            );
            assert_eq!(
                place("a.md", "file:///D:/x/y.md"),
                Some(PathBuf::from(r"D:\x\y.md"))
            );
            assert_eq!(place("a.md", "C:/p/lib"), Some(PathBuf::from(r"C:\p\lib")));
            for never in [
                "",
                "#anchor",
                "http://example.com/node_modules",
                "HTTPS://example.com",
                "//server/share",
                "data:text/plain,x",
                "../outside.md",
                "%zz",
            ] {
                assert_eq!(place("a.md", never), None, "{never}");
            }
        }

        #[test]
        fn folders_are_counted_the_way_file_explorer_counts_them() {
            let target = Path::new(r"C:\p\node_modules");
            let files = [
                r"C:\p\node_modules\left-pad\index.js",
                r"C:\p\node_modules\LEFT-PAD\readme.md",
                r"C:\p\node_modules\a\b\c\x.js",
                r"C:\p\node_modules\top.js",
                // Never counted: the folder being cleaned itself, and anything outside it.
                r"C:\p\elsewhere\y.js",
            ];
            assert_eq!(
                folders_holding(target, files.iter().map(|file| Path::new(*file))),
                4
            );
            assert_eq!(folders_holding(target, std::iter::empty()), 0);
        }

        fn counts(
            taken: u64,
            private: u64,
            other: u64,
            folders: u64,
            uncounted: u64,
        ) -> ListCounts {
            ListCounts {
                taken_files: taken,
                taken_bytes: taken * 10,
                private_or_protected: private,
                multi_name: 0,
                other_staying: other,
                folders,
                uncounted_folders: uncounted,
            }
        }

        fn texts(facts: &[EvidenceFact]) -> Vec<(&str, &str)> {
            facts
                .iter()
                .map(|fact| (fact.id.as_str(), fact.text.as_str()))
                .collect()
        }

        /// Every count about the list comes from the same
        /// list, so the inventory, "It holds" and the last changes agree.
        #[test]
        fn the_list_facts_agree_with_each_other() {
            let now = 1_800_000_000;
            let written = now - 3600;
            let members = |count: usize| {
                (0..count)
                    .map(|index| MemberFile {
                        name: format!("f{index}.js"),
                        modified_unix: Some(written + index as i64),
                    })
                    .collect::<Vec<_>>()
            };
            let facts = list_facts(
                "directory",
                &counts(5, 0, 0, 2, 0),
                &members(5),
                0,
                0,
                true,
                now,
            );
            assert_eq!(
                texts(&facts),
                vec![
                    ("inventory", "Target kind: directory. Files the delete would take: 5 files (50 bytes). Private or protected files that stay: 0. Known shared objects: 0. Known affected references: 0."),
                    ("contents", "It holds 5 files in 2 folders."),
                    ("source-files", "Contains source-code files: yes, 5 of its 5 files (most common: .js (5))."),
                    ("last-changes", "All 5 files were last changed within one hour of each other, as an install or a build writes them; no file was changed after that. The newest change was within the last day."),
                ]
            );
            assert!(facts
                .iter()
                .all(|fact| fact.source
                    == "the files in this list, checked just now (metadata only)"));
            // Files that stay are part of what it holds; folders that stay unlisted are said
            // not to be counted.
            let facts = list_facts(
                "project",
                &counts(3, 1, 2, 4, 2),
                &members(6),
                1,
                2,
                false,
                now,
            );
            assert_eq!(
                facts[0].text,
                "Target kind: project. Files the delete would take: 3 files (30 bytes). Private or protected files that stay: 1. Other files that stay (shared, or kept because a link points to them): 2. Known shared objects: 1. Known affected references: 2."
            );
            assert_eq!(
                facts[1].text,
                "It holds 6 files in 4 folders. Inside the 2 folders the scan keeps as one item that stay, only what Code Hangar's scan recorded is counted."
            );
            assert!(
                facts[1].source.contains("some couldn't be"),
                "{}",
                facts[1].source
            );
            assert!(
                facts[3].text.starts_with("All 6 files were last changed"),
                "{}",
                facts[3].text
            );
            let one = list_facts("directory", &counts(0, 0, 0, 0, 1), &[], 0, 0, true, now);
            assert_eq!(
                texts(&one)[1..],
                [
                    ("contents", "It holds 0 files in 0 folders. Inside the folder the scan keeps as one item that stays, only what Code Hangar's scan recorded is counted."),
                    ("files-inside", "No files were found inside."),
                ]
            );
            // A single file has nothing inside it to count.
            let file = list_facts("file", &counts(1, 0, 0, 0, 0), &members(1), 0, 0, true, now);
            assert_eq!(file.len(), 1);
            assert!(file[0]
                .text
                .contains("Files the delete would take: 1 file (10 bytes)."));
            // A file with more than one name stays, and is
            // counted as staying, never as one the delete would take.
            let hard_linked = ListCounts {
                multi_name: 1,
                ..counts(2, 1, 0, 1, 0)
            };
            let facts = list_facts("directory", &hard_linked, &members(4), 0, 0, true, now);
            assert_eq!(
                texts(&facts)[..2],
                [
                    ("inventory", "Target kind: directory. Files the delete would take: 2 files (20 bytes). Private or protected files that stay: 1. Files with more than one name (hard links) that stay: 1. Known shared objects: 0. Known affected references: 0."),
                    ("contents", "It holds 4 files in 1 folder."),
                ]
            );
        }

        #[test]
        fn the_list_facts_take_the_place_of_the_scan_records() {
            let old = |id: &str| fact(id, "scan record", format!("old {id}"));
            let mut facts = vec![
                old("inventory"),
                old("target"),
                old("choice"),
                old("contents"),
                old("source-files"),
                old("last-changes"),
                old("gitignore"),
            ];
            let new = |id: &str| fact(id, "list", format!("new {id}"));
            splice_list_facts(
                &mut facts,
                vec![new("inventory"), new("contents"), new("files-inside")],
            );
            assert_eq!(
                facts
                    .iter()
                    .map(|fact| fact.text.as_str())
                    .collect::<Vec<_>>(),
                vec![
                    "new inventory",
                    "old target",
                    "old choice",
                    "new contents",
                    "new files-inside",
                    "old gitignore"
                ]
            );
            // Nothing to replace: they go at the end.
            let mut facts = vec![old("choice")];
            splice_list_facts(&mut facts, vec![new("inventory"), new("contents")]);
            assert_eq!(
                facts
                    .iter()
                    .map(|fact| fact.text.as_str())
                    .collect::<Vec<_>>(),
                vec!["old choice", "new inventory", "new contents"]
            );
        }

        /// Files outside the folder being cleaned count once each, when a link the index
        /// matched names something in it, or a Markdown link it couldn't match lands in it
        /// (in a ticked folder the scan keeps as one item the index never holds those files).
        #[test]
        fn files_outside_that_link_into_the_folder_are_counted_once_each() {
            let root = Path::new(r"C:\p");
            let target = Path::new(r"C:\p\node_modules");
            let unindexed = [PathBuf::from(r"C:\p\node_modules")];
            let matched = |source: i64, from: &str, to: &str| IndexLink::Matched {
                source,
                source_path: from.into(),
                target_path: to.into(),
            };
            let unmatched =
                |source: i64, from: &str, relative: &str, text: &str| IndexLink::Unmatched {
                    source,
                    source_path: from.into(),
                    source_relative: relative.into(),
                    text: text.into(),
                };
            let links = [
                // Counted: the folder itself, a file in it (twice from one file), by case too.
                matched(1, r"C:\p\README.md", r"C:\p\node_modules"),
                matched(1, r"C:\p\README.md", r"C:\p\node_modules\a\index.js"),
                matched(2, r"C:\p\docs\guide.md", r"C:\P\NODE_MODULES\b\x.js"),
                unmatched(
                    3,
                    r"C:\p\docs\c.md",
                    "docs/c.md",
                    "../node_modules/left-pad/README.md#use",
                ),
                unmatched(4, r"C:\p\d.md", "d.md", "/node_modules/kind-of/index.js"),
                unmatched(5, r"C:\p\e.md", "e.md", "C:/p/node_modules/x.js"),
                // Not counted: a link elsewhere, a web address, one from inside the folder,
                // a name that only starts the same, and a link above the project root.
                matched(6, r"C:\p\docs\guide.md", r"C:\p\src\main.js"),
                unmatched(
                    7,
                    r"C:\p\f.md",
                    "f.md",
                    "https://example.com/node_modules/x",
                ),
                matched(8, r"C:\p\node_modules\a\README.md", r"C:\p\node_modules\b"),
                matched(9, r"C:\p\g.md", r"C:\p\node_modules2\x"),
                unmatched(10, r"C:\p\h.md", "h.md", "../node_modules/x"),
                unmatched(11, r"C:\p\i.md", "i.md", "missing.md"),
            ];
            assert_eq!(files_linking_in(target, root, &unindexed, &links), 5);
            // An unmatched link that points into the folder being cleaned counts too,
            // indexed or not: the index may not have matched it (another letter case, a
            // name it doesn't hold), and a file that links in is the safe side.
            assert_eq!(files_linking_in(target, root, &[], &links), 5);
            let src = Path::new(r"C:\p\src");
            assert_eq!(files_linking_in(src, root, &[], &links), 1);
        }
    }
}

#[cfg(test)]
mod link_wording_tests {
    use super::{already_broken_sentence, evidence_from_plan, is_already_broken_link};
    use hangar_core::DanglingAfter;

    fn link(path: &str, target: &str, kind: &str, cross_project: bool) -> DanglingAfter {
        DanglingAfter {
            referrer_node_id: 1,
            path: path.into(),
            missing_path: target.into(),
            confidence: "High".into(),
            project_id: Some(1),
            project_name: Some("docs".into()),
            dependency_kind: kind.into(),
            cross_project,
        }
    }

    #[test]
    fn local_rows_are_already_broken_and_worded_like_the_page() {
        // Same rule as the page's isAlreadyBrokenLink.
        assert!(is_already_broken_link(&link(
            "README.md",
            "missing-note.md",
            "unresolved_markdown_link",
            false
        )));
        assert!(!is_already_broken_link(&link(
            "README.md",
            "a.md",
            "markdown_link",
            false
        )));
        assert!(!is_already_broken_link(&link(
            "flow.json",
            "m.safetensors",
            "workflow",
            false
        )));
        assert!(!is_already_broken_link(&link(
            "x.md",
            "m.safetensors",
            "missing_model_reference",
            true
        )));
        // Each kind in the page's words (dependentSentence).
        assert_eq!(
            already_broken_sentence(&link(
                "README.md",
                "missing-note.md",
                "unresolved_markdown_link",
                false
            )),
            "README.md links to missing-note.md, which isn't there now"
        );
        assert_eq!(
            already_broken_sentence(&link(
                "flow.json",
                "m.safetensors",
                "missing_model_reference",
                false
            )),
            "flow.json links to m.safetensors, which isn't there now"
        );
        assert_eq!(
            already_broken_sentence(&link(
                "README.md",
                "shared.md",
                "ambiguous_markdown_link",
                false
            )),
            "README.md links to shared.md, which matches more than one file"
        );
        assert_eq!(
            already_broken_sentence(&link(
                "workflows/big.json",
                "workflows/big.json",
                "workflow_unparsed",
                false
            )),
            "Code Hangar couldn't read the links in workflows/big.json"
        );
        assert_eq!(
            already_broken_sentence(&link(
                "workflows/bad.json",
                "workflows/bad.json",
                "workflow_parse_error",
                false
            )),
            "Code Hangar couldn't read the links in workflows/bad.json"
        );
    }

    fn plan() -> hangar_core::OperationPlan {
        hangar_core::OperationPlan {
            mutation_scope: Default::default(),
            plan_id: "p".into(),
            schema: "s".into(),
            created_at: "0".into(),
            target: hangar_core::OperationPlanTarget {
                node_id: 1,
                project_id: 1,
                kind: "directory".into(),
                path: "C:/p/docs".into(),
                display_name: "docs".into(),
            },
            action_label: "check".into(),
            items: Vec::new(),
            recoverable_bytes: hangar_core::RecoverableBytes {
                owned: 0,
                orphaned_on_removal: 0,
                total: 0,
                partial: false,
            },
            shared_assets: Vec::new(),
            dangling_after: Vec::new(),
            sensitive_files: Vec::new(),
            protected_hits: Vec::new(),
            git_warnings: Vec::new(),
            confidence_summary: hangar_core::ConfidenceSummary {
                high: 0,
                medium: 0,
                low: 0,
                unknown: 0,
            },
            recommended_action: String::new(),
            read_only_preview: true,
            plan_stale: false,
            partial_footprint: false,
            relationship_evidence_complete: true,
            dangling_truncated: false,
            external_services_unaffected: true,
            target_fingerprint: "f".into(),
            orphaned_files: Vec::new(),
        }
    }

    /// How much there is elsewhere that only this uses is the person's to see, not an app's.
    #[cfg(feature = "agent_automation")]
    #[test]
    fn a_cleanup_check_tells_an_app_no_size_from_another_project() {
        let mut plan = plan();
        plan.recoverable_bytes = hangar_core::RecoverableBytes {
            owned: 40,
            orphaned_on_removal: 12_000,
            total: 12_040,
            partial: false,
        };
        plan.items = vec![hangar_core::OperationPlanItem {
            node_id: Some(1),
            path: "C:/p/docs".into(),
            display_name: "docs".into(),
            item_kind: "recursive_dir".into(),
            action_label: "check".into(),
            risk: hangar_core::RiskTier::Green,
            confidence: "Medium".into(),
            size_apparent: 40,
            physical_bytes: Some(12_040),
            hardlink_group: None,
            frees_space: true,
            recursive_dir: true,
            child_count: 1,
            partial: false,
        }];
        plan.orphaned_files = vec![hangar_core::OrphanedFile {
            node_id: 9,
            project_id: 2,
            path: "big.bin".into(),
            display_name: "big.bin".into(),
            bytes: 12_000,
        }];
        let mut report = hangar_plan::build_risk_report(&plan);
        let agent = hangar_core::AutomationAgentSummary {
            id: 1,
            name: "App".into(),
            scopes: vec!["build_plan".into()],
            project_ids: vec![1],
            enabled: true,
            created_at: String::new(),
            last_seen_at: None,
        };
        crate::redact_plan_to_grant(&mut plan, &agent, &mut |_| true);
        crate::redact_risk_report_to_grant(&mut report, &agent, &mut |_| true);
        assert_eq!(plan.recoverable_bytes.total, 40);
        assert_eq!(report.recoverable_bytes.total, 40);
        assert_eq!(report.risk_counts[0].physical_bytes, Some(40));
        for seen in [
            serde_json::to_string(&plan).unwrap(),
            serde_json::to_string(&report).unwrap(),
        ] {
            assert!(!seen.contains("12000") && !seen.contains("12040"), "{seen}");
        }
    }

    /// An AI app reads what its second opinion would send. That another project links to what it
    /// checks is said; how many files do, and to which of its files, isn't.
    #[test]
    fn a_second_opinion_for_an_app_counts_no_link_from_another_project() {
        let mut plan = plan();
        plan.dangling_after = vec![
            link("a.md", "art/used.png", "markdown_link", false),
            link("README.md", "copied.md", "unresolved_markdown_link", false),
            link("x.md", "art/used.png", "markdown_link", true),
            link("y.md", "art/used.png", "markdown_link", true),
            link("z.md", "art/other.png", "workflow", true),
        ];
        let person = evidence_from_plan(&plan);
        assert!(person.facts[0]
            .text
            .contains("Known affected references: 4."));

        super::hide_links_from_an_app(&mut plan.dangling_after, &mut |_| false);
        let app = evidence_from_plan(&plan);
        assert!(
            app.facts[0]
                .text
                .contains("Known affected references: 1, and some in other projects."),
            "{}",
            app.facts[0].text
        );
        assert_eq!(app.blockers, person.blockers);
        let facts: String = super::link_facts(&plan.dangling_after)
            .into_iter()
            .map(|fact| fact.text)
            .collect();
        assert_eq!(facts.matches("in another project").count(), 1, "{facts}");
        for hidden in ["other.png", "copied.md", "x.md", "more"] {
            assert!(!facts.contains(hidden), "{hidden} in {facts}");
        }
    }

    #[test]
    fn the_blocker_and_inventory_say_what_the_rows_are() {
        let mut plan = plan();
        plan.dangling_after = vec![link(
            "README.md",
            "missing-note.md",
            "unresolved_markdown_link",
            false,
        )];
        let local_only = evidence_from_plan(&plan);
        assert!(
            local_only.blockers.iter().any(|b| b
                == "Links inside this target are already broken. Nothing outside it is known to break, but check them before cleaning up."),
            "{:?}",
            local_only.blockers
        );
        assert!(!local_only
            .blockers
            .iter()
            .any(|b| b.contains("would affect")));
        // The inventory counts only links that would break, and names the rest apart.
        assert!(local_only.facts[0].text.ends_with(
            "Known affected references: 0. Also 1 link already broken inside it, which cleaning up doesn't break."
        ), "{}", local_only.facts[0].text);
        // An unreadable workflow isn't a broken link.
        plan.dangling_after.push(link(
            "workflows/big.json",
            "workflows/big.json",
            "workflow_unparsed",
            false,
        ));
        let unreadable = evidence_from_plan(&plan);
        assert!(unreadable
            .blockers
            .iter()
            .any(|b| b.contains("match more than one file or couldn't be read")));
        assert!(unreadable.facts[0].text.ends_with(
            "Also 2 link problems already there inside it, which cleaning up doesn't break."
        ));
        plan.dangling_after
            .push(link("other.md", "docs/a.md", "markdown_link", false));
        let mixed = evidence_from_plan(&plan);
        assert!(mixed
            .blockers
            .iter()
            .any(|b| b == "Removing this target would affect known references."));
        assert!(mixed.facts[0]
            .text
            .contains("Known affected references: 1."));
        // Same number of blockers either way: the same rows still block, only the words change.
        assert_eq!(mixed.blockers.len(), local_only.blockers.len());
        assert_eq!(unreadable.blockers.len(), local_only.blockers.len());
    }

    #[test]
    fn link_facts_share_one_budget_of_six_names_with_exact_counts() {
        let forward: Vec<DanglingAfter> = (0..4)
            .map(|i| link(&format!("out-{i}.md"), "docs/a.md", "markdown_link", false))
            .collect();
        let local: Vec<DanglingAfter> = (0..5)
            .map(|i| {
                link(
                    &format!("in-{i}.md"),
                    "gone.md",
                    "unresolved_markdown_link",
                    false,
                )
            })
            .collect();
        let rows: Vec<DanglingAfter> = local.iter().chain(forward.iter()).cloned().collect();
        let facts = super::link_facts(&rows);
        assert_eq!(facts.len(), 2);
        let used = &facts[0].text;
        let broken = &facts[1].text;
        assert_eq!(used.matches(" links to ").count(), 4, "{used}");
        assert!(!used.contains("more"));
        // 4 + 2 = 6 names in all; the other 3 local rows are counted in words.
        assert!(broken.starts_with("5 links already broken, inside the checked files, so cleaning up doesn't change them: "), "{broken}");
        assert_eq!(broken.matches("isn't there now").count(), 2, "{broken}");
        assert!(broken.ends_with(" and 3 more."), "{broken}");

        // Six or more that would break use the whole budget: the local rows keep their count.
        let many: Vec<DanglingAfter> = (0..9)
            .map(|i| link(&format!("out-{i}.md"), "docs/a.md", "markdown_link", false))
            .chain(local.iter().cloned())
            .collect();
        let facts = super::link_facts(&many);
        assert!(facts[0].text.ends_with(" and 3 more."));
        assert_eq!(
            facts[1].text,
            "5 links already broken, inside the checked files, so cleaning up doesn't change them."
        );
        // A mixed local group isn't called broken.
        let mixed = vec![
            link("a.md", "gone.md", "unresolved_markdown_link", false),
            link("w.json", "w.json", "workflow_parse_error", false),
        ];
        assert!(super::link_facts(&mixed)[0]
            .text
            .starts_with("2 link problems already there, inside the checked files, so cleaning up doesn't break a link because of them: "));
    }

    #[test]
    fn a_large_plan_stays_under_the_evidence_size_cap() {
        // Thousands of rows with the longest names a label keeps: the link facts carry at
        // most six bounded names, so the bundle stays well under the 16 KB cap.
        let long = "x".repeat(400);
        let mut plan = plan();
        plan.dangling_after = (0..3000)
            .map(|i| {
                let kind = match i % 3 {
                    0 => "markdown_link",
                    1 => "unresolved_markdown_link",
                    _ => "ambiguous_model_reference",
                };
                let mut row = link(
                    &format!("{long}{i}"),
                    &format!("{long}t{i}"),
                    kind,
                    i % 7 == 0,
                );
                row.project_name = Some(long.clone());
                row
            })
            .collect();
        let mut bundle = evidence_from_plan(&plan);
        let facts = super::link_facts(&plan.dangling_after);
        let names: usize = facts
            .iter()
            .map(|fact| fact.text.matches(" links to ").count())
            .sum();
        assert!(names <= super::LINK_NAME_BUDGET, "{names}");
        let link_bytes: usize = facts.iter().map(|fact| fact.text.len()).sum();
        // Six names, each at most three 160-character labels, plus the fixed words.
        assert!(link_bytes < 6 * 3 * 160 + 600, "{link_bytes}");
        bundle.facts.extend(facts);
        assert!(
            serde_json::to_vec(&bundle).unwrap().len() < hangar_intelligence::MAX_CONTEXT_BYTES
        );
        bundle
            .validate()
            .expect("the bundle stays under the evidence size cap");
    }
}
