pub(crate) use super::text_diff::build_diff;
#[cfg(test)]
use super::text_diff::{myers_ops, OpKind};
use hangar_core::{EditGitContext, EditValidationSummary, FileEditPreview};
use std::path::Path;

pub(crate) const READ_ONLY_REVIEW: &str = "This file is marked read-only. To edit it, clear Read-only in the file's Properties, then open it again.";

pub(crate) fn preview_file_edit(
    state: &super::AppState,
    node_id: i64,
    content: &str,
    expected_content: Option<&str>,
) -> Result<FileEditPreview, String> {
    let (path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    super::validate_ai_explain_disk_target(&path, &project_paths)?;
    // A read-only file would pass review and then fail the save, after a
    // previous version had already been recorded. Say so before review.
    if hangar_fs::inspect_path_identity(Path::new(&path)).readonly {
        return Err(READ_ONLY_REVIEW.to_string());
    }
    let previous_bytes = std::fs::read(&path).map_err(|error| {
        format!("Change review unavailable: the file could not be read ({error}).")
    })?;
    let previous = String::from_utf8(previous_bytes)
        .map_err(|_| "Change review unavailable: this file is not UTF-8 text.".to_string())?;
    super::edit_snapshot::validate_existing_edit_text(&previous)
        .map_err(|error| format!("Change review unavailable: {error}"))?;
    if let Some(expected) = expected_content {
        if blake3::hash(expected.as_bytes()) != blake3::hash(previous.as_bytes()) {
            return Err(
                "Change review stopped: the file changed on disk. Reload it before reviewing your draft."
                    .to_string(),
            );
        }
    }
    if previous == content {
        return Err("There is no change to review.".to_string());
    }
    super::edit_snapshot::validate_edit_content(content)?;
    let validation = validation_summary(Path::new(&path), &previous, content)?;
    let project_id = state
        .db()?
        .node_project_id(node_id)
        .map_err(super::to_message)?
        .ok_or_else(|| {
            "Change review unavailable: the file is no longer attached to a project.".to_string()
        })?;
    let project = state
        .db()?
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| {
            "Can't show the changes: that project is no longer in Code Hangar.".to_string()
        })?;
    let relative_path = Path::new(&path)
        .strip_prefix(Path::new(&project.path))
        .map(|value| hangar_core::normalize_path(&value.to_string_lossy()))
        .map_err(|_| {
            "Can't show the changes: the file is now outside its project folder.".to_string()
        })?;
    let git_context = git_context(state, project_id, &relative_path);
    let diff = build_diff(&previous, content);
    Ok(FileEditPreview {
        node_id,
        project_id,
        before_hash: blake3::hash(previous.as_bytes()).to_hex().to_string(),
        after_hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
        added_lines: diff.added_lines,
        removed_lines: diff.removed_lines,
        hunks: diff.hunks,
        diff_truncated: diff.truncated,
        validation,
        git_context,
    })
}

pub(crate) fn preview_value_edit(
    state: &super::AppState,
    node_id: i64,
    request: &hangar_core::ValueEditRequest,
) -> Result<FileEditPreview, String> {
    let prepared = super::value_edit::prepare_value_edit(state, node_id, request)?;
    preview_file_edit(state, node_id, &prepared.content, Some(&prepared.source))
}

pub(crate) fn enforce_write_validation(
    path: &Path,
    previous: &str,
    proposed: &str,
    origin: &str,
) -> Result<(), String> {
    if origin == "restore" {
        return Ok(());
    }
    validation_summary(path, previous, proposed).map(|_| ())
}

pub(crate) fn validation_summary(
    path: &Path,
    previous: &str,
    proposed: &str,
) -> Result<EditValidationSummary, String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let strict = matches!(extension.as_str(), "json" | "toml");
    let source = matches!(
        extension.as_str(),
        "js" | "jsx"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "py"
            | "pyw"
            | "rs"
            | "go"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "java"
            | "kt"
            | "kts"
            | "cs"
            | "css"
            | "scss"
    );
    // Plain text has no format a change could break: a neutral line, not a warning.
    if matches!(
        extension.as_str(),
        "md" | "markdown" | "txt" | "text" | "rst" | "adoc" | "org"
    ) {
        return Ok(EditValidationSummary {
            status: "plain".to_string(),
            label: "Plain text".to_string(),
            note: format!(
                "A .{extension} file has no format a change could break. Saving keeps a previous version first and stops if the file changed meanwhile. If saving is cut short, the previous version is kept, so you can put it back."
            ),
        });
    }
    if !strict && !source {
        let kind = if extension.is_empty() {
            "this kind of file".to_string()
        } else {
            format!("a .{extension} file")
        };
        return Ok(EditValidationSummary {
            status: "warning".to_string(),
            label: "No format check for this kind of file".to_string(),
            note: format!(
                "Code Hangar can't tell whether a change breaks {kind}, so read the changes yourself. Saving still keeps a previous version first and stops if the file changed meanwhile. If saving is cut short, the previous version is kept, so you can put it back."
            ),
        });
    }
    let before = super::value_edit::validate_content_after_edit(&path.to_string_lossy(), previous);
    let after = super::value_edit::validate_content_after_edit(&path.to_string_lossy(), proposed);
    match after {
        Ok(()) => Ok(EditValidationSummary {
            status: "passed".to_string(),
            label: if strict {
                "File structure is valid".to_string()
            } else {
                "Basic structure check passed".to_string()
            },
            note: if strict {
                format!("The complete {extension} document parsed successfully.")
            } else {
                "Quotes, comments and bracket boundaries passed a lightweight local check. This is not a compiler or proof that the program works."
                    .to_string()
            },
        }),
        Err(error) if !strict && before.is_err() => Ok(EditValidationSummary {
            status: "warning".to_string(),
            label: "Existing structure issue remains".to_string(),
            note: format!(
                "The file already failed this basic check before your changes, so Code Hangar can't say the code is valid ({error})."
            ),
        }),
        Err(error) => Err(format!("Change review blocked: {error}")),
    }
}

fn git_context(state: &super::AppState, project_id: i64, relative_path: &str) -> EditGitContext {
    let change_set = match super::project_review::current_project_git_change_set(state, project_id)
    {
        Ok(change_set) => change_set,
        // No Git program on this PC: say it plainly, and that saving is still safe.
        Err(error) if error == super::project_review::NO_GIT_PROGRAM => {
            return EditGitContext {
                state: "unavailable".to_string(),
                label: "Git isn't installed".to_string(),
                note: "Saving still keeps a previous version first. Install Git for Windows (git-scm.com) to also see Git changes here."
                    .to_string(),
                other_changed_files: 0,
            }
        }
        Err(error) => {
            return EditGitContext {
                state: "unavailable".to_string(),
                label: "Couldn't read Git for this file".to_string(),
                note: format!(
                    "Saving still keeps a previous version first. Git couldn't be read ({error})."
                ),
                other_changed_files: 0,
            }
        }
    };
    if change_set.coverage.level == "none" {
        return EditGitContext {
            state: "not_repository".to_string(),
            label: "This project is not using Git".to_string(),
            note: "There is no Git history, but Code Hangar still keeps a previous version before saving."
                .to_string(),
            other_changed_files: 0,
        };
    }
    let current = change_set
        .files
        .iter()
        .find(|file| exact_change_path_matches(&file.path, relative_path));
    let other_changed_files = change_set
        .files
        .iter()
        .filter(|file| !exact_change_path_matches(&file.path, relative_path))
        .count() as u64;
    let Some(file) = current else {
        return EditGitContext {
            state: "clean".to_string(),
            label: "No pre-existing Git change in this file".to_string(),
            note: if other_changed_files == 0 {
                "Git reports no other local file changes in this project.".to_string()
            } else {
                format!(
                    "Git reports {other_changed_files} other changed file{} in this project. Saving this change doesn't touch them.",
                    if other_changed_files == 1 { "" } else { "s" }
                )
            },
            other_changed_files,
        };
    };
    let staged = file
        .edits
        .iter()
        .any(|edit| edit.source == "Git staged diff");
    let modified = file
        .edits
        .iter()
        .any(|edit| edit.source == "Git working tree diff");
    let untracked = file.edits.iter().any(|edit| edit.source == "Git status");
    let (git_state, label) = if untracked {
        ("untracked", "Git sees this as a new file")
    } else if staged && modified {
        (
            "staged_and_modified",
            "This file already has staged and unstaged changes",
        )
    } else if staged {
        ("staged", "This file already has staged changes")
    } else {
        ("modified", "This file already has local changes")
    };
    EditGitContext {
        state: git_state.to_string(),
        label: label.to_string(),
        note: "The changes shown are against the file as it is now. Code Hangar never stages, reverts or overwrites your other Git changes."
            .to_string(),
        other_changed_files,
    }
}

fn exact_change_path_matches(recorded: &str, selected: &str) -> bool {
    hangar_core::normalize_path(recorded) == hangar_core::normalize_path(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DI-13: the review never promises a save can't be cut short. An in-place
    /// save isn't crash-atomic; what it promises is the previous version.
    #[test]
    fn the_review_promises_the_previous_version_not_an_unbreakable_save() {
        let source = include_str!("edit_review.rs");
        assert!(!source.contains(concat!("never leaves a ", "half-saved")));
        assert_eq!(
            source
                .matches(
                    "If saving is cut short, the previous version is kept, so you can put it back."
                )
                .count(),
            // The two review texts, and this test.
            3
        );
    }

    #[test]
    fn myers_diff_keeps_separate_edits_and_context() {
        let diff = build_diff(
            "one\ntwo\nthree\nfour\nfive\n",
            "one\nTWO\nthree\nfour\nFIVE\n",
        );
        assert_eq!(diff.added_lines, 2);
        assert_eq!(diff.removed_lines, 2);
        let kinds = diff
            .hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter().map(|line| line.kind.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(kinds.iter().filter(|kind| **kind == "added").count(), 2);
        assert_eq!(kinds.iter().filter(|kind| **kind == "removed").count(), 2);
    }

    #[test]
    fn final_newline_is_disclosed() {
        let diff = build_diff("same\n", "same");
        assert_eq!(diff.added_lines, 1);
        assert_eq!(diff.removed_lines, 1);
        assert!(diff.hunks[0].lines[0].content.contains("last line break"));
    }

    #[test]
    fn crlf_to_lf_change_is_visible_in_the_review_diff() {
        let diff = build_diff("one\r\ntwo\r\n", "one\ntwo\n");
        assert_eq!(diff.added_lines, 2);
        assert_eq!(diff.removed_lines, 2);
        let lines = diff
            .hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .collect::<Vec<_>>();
        // Shown text carries no stray "\r".
        assert!(lines.iter().all(|line| !line.content.ends_with('\r')));
        assert!(lines
            .iter()
            .any(|line| line.kind == "note" && line.content.contains("line endings changed")));
        // Unchanged CRLF text is still no change at all.
        assert!(build_diff("one\r\ntwo\r\n", "one\r\ntwo\r\n")
            .hunks
            .is_empty());
    }

    #[test]
    fn dropping_a_bom_is_visible_in_the_review_diff() {
        let diff = build_diff("\u{FEFF}one\r\ntwo\r\n", "one\r\ntwo\r\n");
        assert_eq!(diff.removed_lines, 1);
        assert!(diff
            .hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .any(|line| line.kind == "note" && line.content.contains("(BOM)")));
    }

    #[test]
    fn myers_ops_reconstruct_both_sides_for_edge_cases() {
        let cases = [
            (vec![], vec!["one", "two"]),
            (vec!["one", "two"], vec![]),
            (vec!["two", "three"], vec!["one", "two", "three"]),
            (vec!["one", "two"], vec!["one", "two", "three"]),
            (vec!["one", "two", "three"], vec!["one", "three"]),
            (vec!["a", "b", "c", "d"], vec!["a", "B", "c", "D"]),
        ];
        for (before, after) in cases {
            let ops = myers_ops(&before, &after).expect("small changes should use Myers");
            let reconstructed_before = ops
                .iter()
                .filter(|op| !matches!(op.kind, OpKind::Added))
                .map(|op| op.content.as_str())
                .collect::<Vec<_>>();
            let reconstructed_after = ops
                .iter()
                .filter(|op| !matches!(op.kind, OpKind::Removed))
                .map(|op| op.content.as_str())
                .collect::<Vec<_>>();
            assert_eq!(reconstructed_before, before);
            assert_eq!(reconstructed_after, after);
        }
    }

    #[test]
    fn invalid_new_structure_is_blocked_but_existing_source_damage_is_disclosed() {
        let path = Path::new("screen.ts");
        assert!(
            validation_summary(path, "const ok = true;\n", "const bad = \"oops;\n")
                .unwrap_err()
                .contains("blocked")
        );
        let existing =
            validation_summary(path, "const bad = \"old;\n", "const bad = \"new;\n").unwrap();
        assert_eq!(existing.status, "warning");
    }

    #[test]
    fn files_without_a_format_check_say_so_in_plain_words() {
        // Live walk 19 Nov: a plain .md save showed a yellow warning for nothing.
        let plain = validation_summary(Path::new("README.md"), "old\n", "new\n").unwrap();
        assert_eq!(plain.status, "plain");
        assert_eq!(plain.label, "Plain text");
        assert!(plain.note.contains("keeps a previous version first"));
        let markdown = validation_summary(Path::new("setup.ini"), "old\n", "new\n").unwrap();
        assert_eq!(markdown.status, "warning");
        assert_eq!(markdown.label, "No format check for this kind of file");
        assert!(markdown.note.contains("breaks a .ini file"));
        assert!(markdown.note.contains("keeps a previous version first"));
        assert!(markdown.note.contains("stops if the file changed"));
        for jargon in ["parser", "atomic", "enforce"] {
            assert!(!markdown.note.contains(jargon), "{jargon}");
            assert!(!markdown.label.contains(jargon), "{jargon}");
        }
        let bare = validation_summary(Path::new("LICENSE"), "old\n", "new\n").unwrap();
        assert!(bare.note.contains("breaks this kind of file,"));
    }

    #[test]
    fn git_context_path_matching_normalizes_separators_but_never_folds_case() {
        assert!(exact_change_path_matches("src\\app.ts", "src/app.ts"));
        assert!(!exact_change_path_matches("README.md", "readme.md"));
    }
}
