use hangar_core::{
    ControlledCheckRun, CorrectionCheckItem, CorrectionStaticCheckReport, ProjectCheckDefinition,
};
use pulldown_cmark::{Event, Parser, Tag};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_CHECKED_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 512 * 1024;
const MAX_EXECUTABLE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PATH_ENTRIES: usize = 256;
const MAX_LOCAL_AUTHORITY_ANCESTORS: usize = 256;
const CHECK_TIMEOUT_SECONDS: u64 = 120;
const CHECK_MEMORY_LIMIT_MIB: u64 = 2048;
const CHECK_PROCESS_LIMIT: u32 = 32;
const OUTPUT_LIMIT_BYTES: usize = 64 * 1024;
const OUTPUT_DRAIN_GRACE_SECONDS: u64 = 2;
const RISK_DISCLOSURE: &str = "This runs code supplied by this project. A known command is not a sandbox and does not make the project harmless. Approval applies only to this project, this exact manifest and this exact local executable.";

#[cfg(test)]
pub(crate) static CONTROLLED_CHECK_TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Who is looking at a project's checks, which decides what detection may read and which
/// fingerprint is handed out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CheckReader {
    /// The person, or a connected app that may read file contents (`read_body`): checks
    /// come from what the manifests say (a `test` script, a pytest section) and the
    /// fingerprint is the approval fingerprint, which hashes the manifest's bytes.
    Contents,
    /// A connected app that may see names, sizes and dates but not what's inside files.
    /// Checks come from manifest file NAMES alone (package.json offers npm test and npm
    /// build whether or not it has those scripts; a missing script fails as an ordinary
    /// check failure), and the fingerprint handed out replaces the manifest's bytes with its
    /// size and modified time. Approval still binds to the content fingerprint, kept here.
    NamesOnly,
}

#[derive(Clone)]
pub(crate) struct CommandSpec {
    pub(crate) definition: ProjectCheckDefinition,
    /// The fingerprint an approval is stored and checked against: it hashes the manifest's
    /// bytes, so any change to the manifest invalidates the approval. For a `Contents` reader
    /// it equals `definition.fingerprint`; it is never handed to a `NamesOnly` reader.
    approval_fingerprint: String,
    executable: PathBuf,
    executable_volume_id: String,
    executable_inode_key: String,
    executable_hash: String,
    safe_path: OsString,
    args: Vec<String>,
}

pub(crate) fn static_correction_check(
    state: &super::AppState,
    node_id: i64,
) -> Result<CorrectionStaticCheckReport, String> {
    let (path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    super::validate_ai_explain_disk_target(&path, &project_paths)?;
    let project_id = state
        .db()?
        .node_project_id(node_id)
        .map_err(super::to_message)?
        .ok_or_else(|| {
            "Quick check unavailable: this file isn't part of a project any more.".to_string()
        })?;
    let mut source_file =
        hangar_fs::open_local_file_no_recall(Path::new(&path)).map_err(|error| {
            format!("Quick check unavailable: Code Hangar couldn't look at the file ({error}).")
        })?;
    let metadata = source_file.metadata().map_err(|error| {
        format!("Quick check unavailable: Code Hangar couldn't look at the file ({error}).")
    })?;
    if !metadata.is_file() {
        return Err("Quick check unavailable: this item is not a regular file.".to_string());
    }
    if metadata.len() > MAX_CHECKED_FILE_BYTES {
        return Err("Quick check unavailable: this file is too large to check.".to_string());
    }
    let mut source_bytes = Vec::with_capacity(metadata.len() as usize);
    source_file
        .read_to_end(&mut source_bytes)
        .map_err(|error| {
            format!("Quick check unavailable: Code Hangar couldn't read the file ({error}).")
        })?;
    let source = String::from_utf8(source_bytes)
        .map_err(|_| "Quick check unavailable: this file is not UTF-8 text.".to_string())?;

    let structural = structural_check(&path, &source);
    let references = reference_check(state, node_id, project_id, Path::new(&path), &source)?;
    let status = if structural.status == "failed" {
        "failed"
    } else if references.status == "warning" || structural.status == "warning" {
        "warning"
    } else {
        "passed"
    };
    Ok(CorrectionStaticCheckReport {
        node_id,
        project_id,
        path,
        status: status.to_string(),
        checks: vec![structural, references],
        checked_at: chrono::Utc::now().to_rfc3339(),
        executed_project_code: false,
    })
}

fn structural_check(path: &str, source: &str) -> CorrectionCheckItem {
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "md" | "markdown" | "mdx") {
        let token_count = Parser::new(source).count();
        return CorrectionCheckItem {
            id: "structural".to_string(),
            label: "File structure".to_string(),
            status: "passed".to_string(),
            detail: format!("The Markdown reads correctly ({token_count} parts)."),
        };
    }
    let supported = matches!(
        extension.as_str(),
        "json"
            | "toml"
            | "js"
            | "jsx"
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
    if !supported {
        return CorrectionCheckItem {
            id: "structural".to_string(),
            label: "File structure".to_string(),
            status: "not_applicable".to_string(),
            detail: "Code Hangar can't check the structure of this kind of file.".to_string(),
        };
    }
    match super::value_edit::validate_content_after_edit(path, source) {
        Ok(()) => CorrectionCheckItem {
            id: "structural".to_string(),
            label: "File structure".to_string(),
            status: "passed".to_string(),
            detail: "The whole file passed the format check.".to_string(),
        },
        Err(detail) => CorrectionCheckItem {
            id: "structural".to_string(),
            label: "File structure".to_string(),
            status: "failed".to_string(),
            detail,
        },
    }
}

fn reference_check(
    state: &super::AppState,
    node_id: i64,
    project_id: i64,
    file_path: &Path,
    source: &str,
) -> Result<CorrectionCheckItem, String> {
    let relationships = super::node_relationships(state, project_id, node_id)?;
    let root = canonical_project_root(state, project_id)?;
    let mut missing = Vec::new();
    let extension = file_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "md" | "markdown" | "mdx") {
        for event in Parser::new(source) {
            let target = match event {
                Event::Start(Tag::Link { dest_url, .. })
                | Event::Start(Tag::Image { dest_url, .. }) => dest_url.into_string(),
                _ => continue,
            };
            if let Some(reason) = local_link_problem(&root, file_path, &target) {
                missing.push(reason);
            }
            if missing.len() >= 20 {
                break;
            }
        }
    }
    let issue_count = relationships.issues.len();
    if missing.is_empty() && issue_count == 0 {
        return Ok(CorrectionCheckItem {
            id: "references".to_string(),
            label: "Links".to_string(),
            status: "passed".to_string(),
            detail: format!(
                "No broken links found ({} links out, {} links in).",
                relationships.outgoing.len(),
                relationships.incoming.len()
            ),
        });
    }
    let mut details = Vec::new();
    if !missing.is_empty() {
        details.push(format!(
            "Links to missing files or to files outside the project: {}.",
            missing.join(", ")
        ));
    }
    if issue_count > 0 {
        let examples = relationships
            .issues
            .iter()
            .take(5)
            .map(|issue| issue.target.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        details.push(format!(
            "Link problems Code Hangar found: {issue_count} ({examples})."
        ));
    }
    Ok(CorrectionCheckItem {
        id: "references".to_string(),
        label: "Links".to_string(),
        status: "warning".to_string(),
        detail: details.join(" "),
    })
}

fn local_link_problem(root: &Path, file_path: &Path, target: &str) -> Option<String> {
    local_link_problem_with_probe(root, file_path, target, |candidate| {
        hangar_fs::validate_local_content_path(candidate).is_ok()
    })
}

fn local_link_problem_with_probe(
    root: &Path,
    file_path: &Path,
    target: &str,
    mut probe: impl FnMut(&Path) -> bool,
) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || trimmed.contains("://")
        || ["mailto:", "data:", "javascript:"].iter().any(|prefix| {
            trimmed
                .get(..prefix.len())
                .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
        })
    {
        return None;
    }
    let without_fragment = trimmed.split_once('#').map_or(trimmed, |(path, _)| path);
    let without_fragment = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(path, _)| path);
    if without_fragment.is_empty() {
        return None;
    }
    let decoded = match decode_link_path(without_fragment) {
        Some(decoded) => decoded,
        None => return Some(target.to_string()),
    };
    if decoded.contains('\0') || decoded.contains(':') {
        return Some(target.to_string());
    }
    let leading_separators = decoded
        .chars()
        .take_while(|character| matches!(character, '/' | '\\'))
        .count();
    if leading_separators > 1 {
        return Some(target.to_string());
    }
    let root_relative = leading_separators == 1;
    let relative_text = if root_relative {
        &decoded[decoded
            .char_indices()
            .nth(1)
            .map_or(decoded.len(), |(index, _)| index)..]
    } else {
        decoded.as_str()
    };
    let relative = Path::new(relative_text);
    if relative.components().any(|component| {
        !matches!(
            component,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) {
        return Some(target.to_string());
    }
    let base = if root_relative {
        root
    } else {
        file_path.parent().unwrap_or(root)
    };
    if !root.is_absolute() || !base.starts_with(root) {
        return Some(target.to_string());
    }
    let candidate = base.join(relative);
    if !candidate.starts_with(root) || !hangar_fs::local_metadata_probe_allowed(&candidate) {
        return Some(target.to_string());
    }
    if probe(&candidate) {
        None
    } else {
        Some(target.to_string())
    }
}

fn decode_link_path(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hi = *bytes.get(index + 1)?;
            let lo = *bytes.get(index + 2)?;
            decoded.push((hex_digit(hi)? << 4) | hex_digit(lo)?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(feature = "mutation")]
pub(crate) fn detect_project_checks(
    state: &super::AppState,
    project_id: i64,
    reader: CheckReader,
) -> Result<Vec<ProjectCheckDefinition>, String> {
    Ok(detect_specs(state, project_id, reader)?
        .into_iter()
        .map(|spec| spec.definition)
        .collect())
}

#[cfg(feature = "mutation")]
pub(crate) fn approve_project_check(
    state: &super::AppState,
    project_id: i64,
    check_id: &str,
    fingerprint: &str,
    reader: CheckReader,
) -> Result<ProjectCheckDefinition, String> {
    validate_check_identity(check_id, fingerprint)?;
    let mut specs = detect_specs(state, project_id, reader)?;
    let spec = specs
        .iter_mut()
        .find(|candidate| candidate.definition.id == check_id)
        .ok_or_else(|| "That project check is no longer detected.".to_string())?;
    if spec.definition.fingerprint != fingerprint {
        return Err(
            "Approval refused: the project manifest changed. Review the detected check again."
                .to_string(),
        );
    }
    // The approval is stored against the content fingerprint, whichever one the reader saw,
    // so a later change to the manifest's bytes withdraws it for every reader.
    let approved_at = state
        .db()?
        .set_project_check_approval(project_id, check_id, &spec.approval_fingerprint)
        .map_err(super::to_message)?;
    spec.definition.approved = true;
    spec.definition.approved_at = Some(approved_at);
    // The command is approved again, so there is no longer an older approval to explain.
    spec.definition.previous_approval_at = None;
    Ok(spec.definition.clone())
}

#[cfg(feature = "mutation")]
pub(crate) fn revoke_project_check_approval(
    state: &super::AppState,
    project_id: i64,
    check_id: &str,
) -> Result<bool, String> {
    if check_id.is_empty() || check_id.len() > 64 {
        return Err("That project check id is not valid.".to_string());
    }
    state
        .db()?
        .revoke_project_check_approval(project_id, check_id)
        .map_err(super::to_message)
}

#[cfg(feature = "mutation")]
pub(crate) fn run_project_check(
    state: &super::AppState,
    project_id: i64,
    node_id: i64,
    check_id: &str,
    fingerprint: &str,
    reader: CheckReader,
) -> Result<ControlledCheckRun, String> {
    run_project_check_with_confirmation(
        state,
        project_id,
        node_id,
        check_id,
        fingerprint,
        reader,
        confirm_project_check,
    )
}

#[cfg(feature = "mutation")]
struct CheckedRunTarget {
    project_name: String,
    project_path: String,
    root: PathBuf,
    spec: CommandSpec,
    #[cfg(windows)]
    volume_id: String,
    #[cfg(windows)]
    inode_key: String,
    #[cfg(windows)]
    manifest_volume_id: String,
    #[cfg(windows)]
    manifest_inode_key: String,
    #[cfg(windows)]
    _directory_pins: Vec<fs::File>,
    #[cfg(windows)]
    _manifest_pin: fs::File,
    #[cfg(windows)]
    _executable_pin: fs::File,
}

#[cfg(feature = "mutation")]
fn checked_run_target(
    state: &super::AppState,
    project_id: i64,
    node_id: i64,
    check_id: &str,
    fingerprint: &str,
    reader: CheckReader,
) -> Result<CheckedRunTarget, String> {
    validate_check_identity(check_id, fingerprint)?;
    if state
        .db()?
        .node_project_id(node_id)
        .map_err(super::to_message)?
        != Some(project_id)
    {
        return Err("Didn't run: this file isn't part of this project any more.".to_string());
    }
    let project = super::project_get(state, project_id)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    #[cfg(windows)]
    {
        let path = Path::new(&project.path);
        super::validate_external_local_drive(path)
            .map_err(|reason| format!("Check refused: {reason} Nothing ran."))?;
        hangar_fs::validate_local_scan_root(path).map_err(|_| {
            "Check refused: the project folder or one of its parents is linked, online-only or inaccessible. Nothing ran."
                .to_string()
        })?;
    }
    let root = canonical_project_root(state, project_id)?;
    #[cfg(windows)]
    {
        let mut directory_pins = pin_directory_ancestor_chains([root.as_path()])?;
        let identity = hangar_fs::inspect_path_identity(&root);
        let (Some(volume_id), Some(inode_key)) = (identity.volume_id, identity.inode_key) else {
            return Err("Check refused: Code Hangar couldn't verify the project's folder identity. Nothing ran.".to_string());
        };
        let initial = selected_approved_spec(state, project_id, check_id, fingerprint, reader)?;
        let manifest_path = root.join(&initial.definition.manifest_path);
        let manifest_pin =
            hangar_fs::open_local_file_pinned_no_recall(&manifest_path).map_err(|_| {
                "Check refused: the project manifest changed or could not be pinned. Nothing ran."
                    .to_string()
            })?;
        let manifest_identity = hangar_fs::inspect_path_identity(&manifest_path);
        let (Some(manifest_volume_id), Some(manifest_inode_key)) =
            (manifest_identity.volume_id, manifest_identity.inode_key)
        else {
            return Err(
                "Check refused: the project manifest has no stable local identity. Nothing ran."
                    .to_string(),
            );
        };
        let executable_pin =
            hangar_fs::open_local_file_pinned_no_recall(&initial.executable).map_err(|_| {
                "Check refused: the approved executable changed or could not be pinned. Nothing ran."
                    .to_string()
            })?;
        let executable_parent = initial.executable.parent().ok_or_else(|| {
            "Check refused: the approved executable has no local parent. Nothing ran.".to_string()
        })?;
        let mut authority_directories = vec![executable_parent.to_path_buf()];
        authority_directories.extend(std::env::split_paths(&initial.safe_path));
        directory_pins.extend(pin_directory_ancestor_chains(
            authority_directories.iter().map(PathBuf::as_path),
        )?);

        // Rebuild the complete authority fingerprint while both files are
        // immovable and read-only. This closes the gap between discovery and
        // the two pinned handles above.
        let spec = selected_approved_spec(state, project_id, check_id, fingerprint, reader)?;
        if spec.executable != initial.executable
            || spec.executable_volume_id != initial.executable_volume_id
            || spec.executable_inode_key != initial.executable_inode_key
            || spec.executable_hash != initial.executable_hash
        {
            return Err(
                "Check refused: the approved executable changed while it was being pinned. Nothing ran."
                    .to_string(),
            );
        }
        Ok(CheckedRunTarget {
            project_name: project.name,
            project_path: project.path,
            root,
            spec,
            volume_id,
            inode_key,
            manifest_volume_id,
            manifest_inode_key,
            _directory_pins: directory_pins,
            _manifest_pin: manifest_pin,
            _executable_pin: executable_pin,
        })
    }
    #[cfg(not(windows))]
    {
        let spec = selected_approved_spec(state, project_id, check_id, fingerprint, reader)?;
        Ok(CheckedRunTarget {
            project_name: project.name,
            project_path: project.path,
            root,
            spec,
        })
    }
}

#[cfg(feature = "mutation")]
fn selected_approved_spec(
    state: &super::AppState,
    project_id: i64,
    check_id: &str,
    fingerprint: &str,
    reader: CheckReader,
) -> Result<CommandSpec, String> {
    let spec = detect_specs(state, project_id, reader)?
        .into_iter()
        .find(|candidate| candidate.definition.id == check_id)
        .ok_or_else(|| "That project check is no longer detected.".to_string())?;
    if spec.definition.fingerprint != fingerprint {
        return Err(
            "Check refused: the project manifest or executable changed after approval.".to_string(),
        );
    }
    if !spec.definition.approved {
        return Err("Check refused: approve this exact project check first.".to_string());
    }
    Ok(spec)
}

#[cfg(all(feature = "mutation", windows))]
fn pin_directory_ancestor_chains<'a>(
    directories: impl IntoIterator<Item = &'a Path>,
) -> Result<Vec<fs::File>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut pins = Vec::new();
    for directory in directories {
        if !directory.is_absolute()
            || directory
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
            || !hangar_fs::local_metadata_probe_allowed(directory)
        {
            return Err(
                "Check refused: a required directory is not a direct local path. Nothing ran."
                    .to_string(),
            );
        }
        let mut ancestors = directory
            .ancestors()
            .filter(|ancestor| !ancestor.as_os_str().is_empty())
            .collect::<Vec<_>>();
        if ancestors.len() > MAX_LOCAL_AUTHORITY_ANCESTORS {
            return Err(
                "Check refused: a required path is too deep to pin safely. Nothing ran."
                    .to_string(),
            );
        }
        ancestors.reverse();
        for ancestor in ancestors {
            let pin = hangar_fs::open_local_directory_pinned_no_recall(ancestor).map_err(|_| {
                format!(
                    "Check refused: a directory in {} changed or could not be pinned. Nothing ran.",
                    directory.display()
                )
            })?;
            let identity = hangar_fs::inspect_path_identity(ancestor);
            let (Some(volume_id), Some(inode_key)) = (identity.volume_id, identity.inode_key)
            else {
                return Err(
                    "Check refused: a required directory has no stable local identity. Nothing ran."
                        .to_string(),
                );
            };
            if seen.insert((volume_id, inode_key)) {
                pins.push(pin);
            }
        }
    }
    Ok(pins)
}

#[cfg(feature = "mutation")]
pub(crate) fn run_project_check_with_confirmation(
    state: &super::AppState,
    project_id: i64,
    node_id: i64,
    check_id: &str,
    fingerprint: &str,
    reader: CheckReader,
    confirm: impl FnOnce(&str, &Path, &CommandSpec) -> Result<bool, String>,
) -> Result<ControlledCheckRun, String> {
    let before = checked_run_target(state, project_id, node_id, check_id, fingerprint, reader)?;
    if !confirm(&before.project_name, &before.root, &before.spec)? {
        return Err("Project check was cancelled. Nothing ran.".to_string());
    }
    // A native notice can stay open while the project row, manifest or folder
    // changes. Launch only the exact command and directory the person saw.
    let after = checked_run_target(state, project_id, node_id, check_id, fingerprint, reader)?;
    if after.project_name != before.project_name
        || after.project_path != before.project_path
        || after.root != before.root
        || after.spec.definition.command_label != before.spec.definition.command_label
        || after.spec.executable != before.spec.executable
        || after.spec.executable_volume_id != before.spec.executable_volume_id
        || after.spec.executable_inode_key != before.spec.executable_inode_key
        || after.spec.executable_hash != before.spec.executable_hash
        || after.spec.safe_path != before.spec.safe_path
        || after.spec.args != before.spec.args
        || {
            #[cfg(windows)]
            {
                after.volume_id != before.volume_id
                    || after.inode_key != before.inode_key
                    || after.manifest_volume_id != before.manifest_volume_id
                    || after.manifest_inode_key != before.manifest_inode_key
            }
            #[cfg(not(windows))]
            {
                false
            }
        }
    {
        return Err("The project or check changed while Windows asked for permission. Review it again. Nothing ran.".to_string());
    }
    verify_checked_run_target(&after)?;
    let rollback_snapshot_id = super::edit_snapshot::list_snapshots(state, node_id, 1)?
        .first()
        .map(|snapshot| snapshot.id);
    let spec = after.spec;
    let process = run_bounded_process(&after.root, &spec)?;
    let (stdout, stdout_redactions) = super::redact_secrets(&process.stdout);
    let (stderr, stderr_redactions) = super::redact_secrets(&process.stderr);
    let status = if process.timed_out {
        "timed_out"
    } else if process.exit_code == Some(0) {
        "passed"
    } else {
        "failed"
    };
    let redaction_note = if stdout_redactions + stderr_redactions > 0 {
        format!(
            " {} possible secret(s) were redacted from local output.",
            stdout_redactions + stderr_redactions
        )
    } else {
        String::new()
    };
    Ok(ControlledCheckRun {
        project_id,
        node_id,
        check_id: spec.definition.id,
        label: spec.definition.label,
        command_label: spec.definition.command_label,
        status: status.to_string(),
        exit_code: process.exit_code,
        duration_ms: process.duration_ms,
        stdout,
        stderr: format!("{}{redaction_note}", stderr),
        output_truncated: process.output_truncated,
        rollback_snapshot_id,
        rollback_available: rollback_snapshot_id.is_some(),
        checked_at: chrono::Utc::now().to_rfc3339(),
        limits_summary: format!(
            "{}s wall timeout, {} MiB job memory, {} processes maximum, below-normal priority, 64 KiB retained per output stream.",
            CHECK_TIMEOUT_SECONDS, CHECK_MEMORY_LIMIT_MIB, CHECK_PROCESS_LIMIT
        ),
    })
}

#[cfg(all(feature = "mutation", windows))]
fn verify_checked_run_target(target: &CheckedRunTarget) -> Result<(), String> {
    let root = hangar_fs::inspect_path_identity(&target.root);
    let manifest =
        hangar_fs::inspect_path_identity(&target.root.join(&target.spec.definition.manifest_path));
    let executable = hangar_fs::inspect_path_identity(&target.spec.executable);
    let unchanged = root.volume_id.as_deref() == Some(target.volume_id.as_str())
        && root.inode_key.as_deref() == Some(target.inode_key.as_str())
        && manifest.volume_id.as_deref() == Some(target.manifest_volume_id.as_str())
        && manifest.inode_key.as_deref() == Some(target.manifest_inode_key.as_str())
        && executable.volume_id.as_deref() == Some(target.spec.executable_volume_id.as_str())
        && executable.inode_key.as_deref() == Some(target.spec.executable_inode_key.as_str());
    if !unchanged {
        return Err(
            "The project, manifest or executable path changed before launch. Nothing ran."
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(all(feature = "mutation", not(windows)))]
fn verify_checked_run_target(_target: &CheckedRunTarget) -> Result<(), String> {
    Err("Controlled project checks are currently available only on Windows.".to_string())
}

#[cfg(all(feature = "mutation", windows))]
fn dialog_safe_text(value: &str) -> String {
    use std::fmt::Write;

    let mut safe = String::new();
    for character in value.chars() {
        if character.is_control()
            || matches!(character, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{206F}')
        {
            let _ = write!(safe, "\\u{{{:X}}}", character as u32);
        } else {
            safe.push(character);
        }
    }
    safe
}

#[cfg(all(feature = "mutation", windows))]
fn confirm_project_check(
    project_name: &str,
    root: &Path,
    check: &CommandSpec,
) -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing ran.".to_string()
    })?;

    let title = "Code Hangar: run project tests?";
    // When an AI app caused this question, the person didn't ask for it: say so.
    let closing = if hangar_core::ai_caused_questions() {
        format!(
            "{} asked to run it. Choose Yes only if you want it to run. No runs nothing.",
            crate::safe_export::ai_asker_label()
        )
    } else {
        "Choose Yes only if you just asked for this in Code Hangar. No runs nothing.".to_string()
    };
    let base = format!(
        "Run this project's tests?\n\nProject: {}\nFolder: {}\nCommand: {}\nProgram: {}\n\nThis runs code that comes with the project, with time and memory limits but no sandbox. It can read or change files and may use the internet.\n\n{closing}",
        dialog_safe_text(project_name),
        dialog_safe_text(&root.to_string_lossy()),
        dialog_safe_text(&check.definition.command_label),
        dialog_safe_text(&check.executable.to_string_lossy()),
    );
    // A question an AI app caused: a quick Yes is asked again (`guarded_yes`).
    hangar_core::guarded_yes(|asked_again| {
        let text = if asked_again {
            format!("{base}\n\n{}", hangar_core::QUICK_YES_AGAIN)
        } else {
            base.clone()
        };
        crate::native_question::ask_yes_no(title, &text)?.ok_or_else(|| {
            "Windows couldn't show the project-check confirmation. Nothing ran.".to_string()
        })
    })
}

#[cfg(all(feature = "mutation", not(windows)))]
fn confirm_project_check(
    _project_name: &str,
    _root: &Path,
    _check: &CommandSpec,
) -> Result<bool, String> {
    Err("Controlled project checks are currently available only on Windows.".to_string())
}

#[cfg(feature = "mutation")]
fn validate_check_identity(check_id: &str, fingerprint: &str) -> Result<(), String> {
    if check_id.is_empty()
        || check_id.len() > 64
        || !check_id
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, b':' | b'-' | b'_'))
    {
        return Err("That project check id is not valid.".to_string());
    }
    if fingerprint.len() != 64 || !fingerprint.bytes().all(|value| value.is_ascii_hexdigit()) {
        return Err("That project check fingerprint is not valid.".to_string());
    }
    Ok(())
}

#[cfg(feature = "mutation")]
fn detect_specs(
    state: &super::AppState,
    project_id: i64,
    reader: CheckReader,
) -> Result<Vec<CommandSpec>, String> {
    let root = canonical_project_root(state, project_id)?;
    let mut specs = Vec::new();
    if let Some(manifest) = read_small_manifest(&root.join("package.json"))? {
        // Which scripts package.json declares is what's inside it: a NamesOnly reader is
        // offered both npm checks from the file's name alone (and is never told whether
        // the JSON is valid), and a missing script fails as an ordinary check failure.
        let scripts: Vec<&str> = match reader {
            CheckReader::Contents => {
                let package: serde_json::Value =
                    serde_json::from_slice(&manifest.bytes).map_err(|error| {
                        format!("Project checks unavailable: package.json is invalid ({error}).")
                    })?;
                match package.get("scripts").and_then(|value| value.as_object()) {
                    Some(scripts) => ["test", "build"]
                        .into_iter()
                        .filter(|script| {
                            scripts
                                .get(*script)
                                .and_then(|value| value.as_str())
                                .is_some_and(|value| !value.trim().is_empty())
                        })
                        .collect(),
                    None => Vec::new(),
                }
            }
            CheckReader::NamesOnly => vec!["test", "build"],
        };
        for (script, id, label, args) in [
            ("test", "npm:test", "Project tests", vec!["test"]),
            ("build", "npm:build", "Project build", vec!["run", "build"]),
        ] {
            if scripts.contains(&script) {
                if let Some(spec) = make_spec(
                    state,
                    project_id,
                    &root,
                    id,
                    label,
                    &format!("npm {script}"),
                    "package.json",
                    &manifest,
                    "npm.cmd",
                    &args,
                    reader,
                )? {
                    specs.push(spec);
                }
            }
        }
    }
    if let Some(manifest) = read_small_manifest(&root.join("Cargo.toml"))? {
        if let Some(spec) = make_spec(
            state,
            project_id,
            &root,
            "cargo:check",
            "Rust compile check",
            "cargo check",
            "Cargo.toml",
            &manifest,
            "cargo.exe",
            &["check"],
            reader,
        )? {
            specs.push(spec);
        }
        if let Some(spec) = make_spec(
            state,
            project_id,
            &root,
            "cargo:test",
            "Rust tests",
            "cargo test",
            "Cargo.toml",
            &manifest,
            "cargo.exe",
            &["test"],
            reader,
        )? {
            specs.push(spec);
        }
    }
    if let Some(manifest) = read_small_manifest(&root.join("go.mod"))? {
        if let Some(spec) = make_spec(
            state,
            project_id,
            &root,
            "go:test",
            "Go tests",
            "go test ./...",
            "go.mod",
            &manifest,
            "go.exe",
            &["test", "./..."],
            reader,
        )? {
            specs.push(spec);
        }
    }
    let pytest_manifest = if let Some(manifest) = read_small_manifest(&root.join("pytest.ini"))? {
        Some(("pytest.ini", manifest))
    } else {
        read_small_manifest(&root.join("pyproject.toml"))?
            .map(|manifest| ("pyproject.toml", manifest))
    };
    if let Some((manifest_name, manifest)) = pytest_manifest {
        // Whether pyproject.toml configures pytest is what's inside it: a NamesOnly reader
        // is offered the pytest check from the file's name alone.
        let offered = manifest_name == "pytest.ini"
            || reader == CheckReader::NamesOnly
            || String::from_utf8_lossy(&manifest.bytes).contains("[tool.pytest.ini_options]");
        if offered {
            if let Some(spec) = make_spec(
                state,
                project_id,
                &root,
                "python:pytest",
                "Python tests",
                "python -m pytest",
                manifest_name,
                &manifest,
                "python.exe",
                &["-m", "pytest"],
                reader,
            )? {
                specs.push(spec);
            }
        }
    }
    Ok(specs)
}

#[cfg(feature = "mutation")]
#[allow(clippy::too_many_arguments)]
fn make_spec(
    state: &super::AppState,
    project_id: i64,
    root: &Path,
    id: &str,
    label: &str,
    command_label: &str,
    manifest_path: &str,
    manifest: &Manifest,
    executable: &str,
    args: &[&str],
    reader: CheckReader,
) -> Result<Option<CommandSpec>, String> {
    let Some(resolved) = resolve_controlled_executable(root, executable)? else {
        return Ok(None);
    };
    // Both fingerprints hash the same command, executable and PATH; they differ only in
    // what stands for the manifest: its bytes (the approval fingerprint), or its size and
    // modified time (the one a NamesOnly reader is given, so it can't confirm a guess of
    // the manifest's text), salted with the project so equal manifests don't compare.
    let fingerprint_with = |domain: &str, manifest_part: &[u8]| {
        let mut hasher = blake3::Hasher::new();
        for value in [domain, id, command_label, manifest_path, executable] {
            hasher.update(value.as_bytes());
            hasher.update(&[0]);
        }
        hash_os_string(&mut hasher, resolved.path.as_os_str());
        hasher.update(resolved.volume_id.as_bytes());
        hasher.update(&[0]);
        hasher.update(resolved.inode_key.as_bytes());
        hasher.update(&[0]);
        hasher.update(resolved.content_hash.as_bytes());
        hasher.update(&[0]);
        hash_os_string(&mut hasher, &resolved.safe_path);
        hasher.update(manifest_part);
        for arg in args {
            hasher.update(&[0]);
            hasher.update(arg.as_bytes());
        }
        hasher.finalize().to_hex().to_string()
    };
    let fingerprint = fingerprint_with("controlled-check-v2", &manifest.bytes);
    let shown_fingerprint = match reader {
        CheckReader::Contents => fingerprint.clone(),
        CheckReader::NamesOnly => {
            let mut stamp = Vec::with_capacity(32);
            stamp.extend_from_slice(&project_id.to_le_bytes());
            stamp.extend_from_slice(&manifest.len.to_le_bytes());
            stamp.extend_from_slice(&manifest.modified_nanos.to_le_bytes());
            fingerprint_with("controlled-check-names-v1", &stamp)
        }
    };
    let approval = state
        .db()?
        .project_check_approval(project_id, id)
        .map_err(super::to_message)?;
    let approved = approval
        .as_ref()
        .is_some_and(|(stored, _)| stored == &fingerprint);
    let approved_at = approval
        .as_ref()
        .filter(|(stored, _)| stored == &fingerprint)
        .map(|(_, approved_at)| approved_at.clone());
    // An approval that no longer matches is not silently forgotten: the person approved this
    // command once, and the app tells them it changed rather than asking again as if it were new.
    let previous_approval_at = approval
        .as_ref()
        .filter(|(stored, _)| stored != &fingerprint)
        .map(|(_, approved_at)| approved_at.clone());
    Ok(Some(CommandSpec {
        definition: ProjectCheckDefinition {
            id: id.to_string(),
            label: label.to_string(),
            command_label: command_label.to_string(),
            manifest_path: manifest_path.to_string(),
            fingerprint: shown_fingerprint,
            approved,
            approved_at,
            previous_approval_at,
            timeout_seconds: CHECK_TIMEOUT_SECONDS,
            memory_limit_mib: CHECK_MEMORY_LIMIT_MIB,
            process_limit: CHECK_PROCESS_LIMIT,
            risk_disclosure: RISK_DISCLOSURE.to_string(),
        },
        approval_fingerprint: fingerprint,
        executable: resolved.path,
        executable_volume_id: resolved.volume_id,
        executable_inode_key: resolved.inode_key,
        executable_hash: resolved.content_hash,
        safe_path: resolved.safe_path,
        args: args.iter().map(|value| (*value).to_string()).collect(),
    }))
}

#[cfg(feature = "mutation")]
struct ResolvedExecutable {
    path: PathBuf,
    volume_id: String,
    inode_key: String,
    content_hash: String,
    safe_path: OsString,
}

#[cfg(feature = "mutation")]
fn hash_os_string(hasher: &mut blake3::Hasher, value: &std::ffi::OsStr) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for unit in value.encode_wide() {
            hasher.update(&unit.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        hasher.update(value.as_bytes());
    }
    hasher.update(&[0]);
}

#[cfg(feature = "mutation")]
fn resolve_controlled_executable(
    project_root: &Path,
    executable_name: &str,
) -> Result<Option<ResolvedExecutable>, String> {
    let raw_path = std::env::var_os("PATH").ok_or_else(|| {
        format!(
            "Project checks unavailable: PATH is missing, so {executable_name} cannot be resolved safely."
        )
    })?;
    resolve_controlled_executable_with_path(project_root, executable_name, &raw_path, |directory| {
        #[cfg(windows)]
        {
            pin_directory_ancestor_chains([directory])
        }
        #[cfg(not(windows))]
        {
            let _ = directory;
            Ok(Vec::new())
        }
    })
}

#[cfg(feature = "mutation")]
fn resolve_controlled_executable_with_path(
    project_root: &Path,
    executable_name: &str,
    raw_path: &std::ffi::OsStr,
    mut pin_directory: impl FnMut(&Path) -> Result<Vec<fs::File>, String>,
) -> Result<Option<ResolvedExecutable>, String> {
    let entries = std::env::split_paths(raw_path).collect::<Vec<_>>();
    if entries.len() > MAX_PATH_ENTRIES {
        return Err(
            "Project checks unavailable: PATH has too many entries to verify safely.".to_string(),
        );
    }

    let project_identity = hangar_fs::inspect_path_identity(project_root);
    let (Some(project_volume), Some(project_inode)) = (
        project_identity.volume_id.as_deref(),
        project_identity.inode_key.as_deref(),
    ) else {
        return Err(
            "Project checks unavailable: the project folder identity could not be verified."
                .to_string(),
        );
    };

    let mut safe_entries = Vec::new();
    let mut resolved = None;
    let mut path_pins = Vec::new();
    for entry in entries {
        if entry.as_os_str().is_empty()
            || !entry.is_absolute()
            || entry
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
            || !hangar_fs::local_metadata_probe_allowed(&entry)
        {
            continue;
        }
        let Ok(directory) = hangar_fs::validate_local_scan_root(&entry) else {
            continue;
        };
        if path_identity_is_at_or_below(&directory, project_volume, project_inode) {
            // A project-controlled PATH directory would allow the project to
            // replace the bootstrap command before approval. It is omitted
            // from both initial resolution and the child process environment.
            continue;
        }
        // Never leave an unpinnable directory available to descendant command
        // lookup. Omit unused entries from both resolution and the child PATH;
        // refuse if the entry supplies the executable we would otherwise pick.
        // Retain eligible chains throughout discovery, then checked_run_target
        // pins the complete selected PATH again before rebuilding the fingerprint.
        match pin_directory(&directory) {
            Ok(pins) => path_pins.extend(pins),
            Err(error) => {
                if resolved.is_none()
                    && hangar_fs::open_local_file_pinned_no_recall(&directory.join(executable_name))
                        .is_ok()
                {
                    return Err(error);
                }
                continue;
            }
        }
        safe_entries.push(directory.clone());
        if resolved.is_some() {
            continue;
        }
        let candidate = directory.join(executable_name);
        let Ok(mut file) = hangar_fs::open_local_file_pinned_no_recall(&candidate) else {
            continue;
        };
        let metadata = file.metadata().map_err(|error| {
            format!(
                "Project checks unavailable: {executable_name} could not be inspected ({error})."
            )
        })?;
        if !metadata.is_file() || metadata.len() > MAX_EXECUTABLE_BYTES {
            continue;
        }
        let identity = hangar_fs::inspect_path_identity(&candidate);
        let (Some(volume_id), Some(inode_key)) = (identity.volume_id, identity.inode_key) else {
            return Err(format!(
                "Project checks unavailable: {executable_name} has no stable local identity."
            ));
        };
        let mut hasher = blake3::Hasher::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).map_err(|error| {
                format!(
                    "Project checks unavailable: {executable_name} could not be hashed ({error})."
                )
            })?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        file.seek(SeekFrom::Start(0)).map_err(|error| {
            format!(
                "Project checks unavailable: {executable_name} could not be reset after hashing ({error})."
            )
        })?;
        resolved = Some((
            candidate,
            volume_id,
            inode_key,
            hasher.finalize().to_hex().to_string(),
        ));
    }

    let Some((path, volume_id, inode_key, content_hash)) = resolved else {
        return Ok(None);
    };
    let safe_path = std::env::join_paths(safe_entries).map_err(|_| {
        "Project checks unavailable: the verified local PATH could not be represented safely."
            .to_string()
    })?;
    Ok(Some(ResolvedExecutable {
        path,
        volume_id,
        inode_key,
        content_hash,
        safe_path,
    }))
}

#[cfg(feature = "mutation")]
fn path_identity_is_at_or_below(path: &Path, volume_id: &str, inode_key: &str) -> bool {
    path.ancestors()
        .take(MAX_LOCAL_AUTHORITY_ANCESTORS)
        .any(|ancestor| {
            let identity = hangar_fs::inspect_path_identity(ancestor);
            identity.volume_id.as_deref() == Some(volume_id)
                && identity.inode_key.as_deref() == Some(inode_key)
        })
}

fn canonical_project_root(state: &super::AppState, project_id: i64) -> Result<PathBuf, String> {
    let project = super::project_get(state, project_id)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    let project_path = Path::new(&project.path);
    if !hangar_fs::local_metadata_probe_allowed(project_path) {
        return Err(
            "Project checks unavailable: the project root is not on a direct local drive."
                .to_string(),
        );
    }
    hangar_fs::validate_local_scan_root(project_path).map_err(|error| {
        format!("Project checks unavailable: the project root could not be opened ({error}).")
    })
}

/// A project manifest as detection read it: its bytes (only ever hashed into the approval
/// fingerprint or parsed for a `Contents` reader) and the size and modified time the
/// fingerprint a `NamesOnly` reader is given is built from.
struct Manifest {
    bytes: Vec<u8>,
    len: u64,
    modified_nanos: i128,
}

fn read_small_manifest(path: &Path) -> Result<Option<Manifest>, String> {
    if !hangar_fs::local_metadata_entry_exists(path) {
        return Ok(None);
    }
    let mut file = hangar_fs::open_local_file_no_recall(path).map_err(|error| {
        format!("Project checks unavailable: a manifest could not be inspected ({error}).")
    })?;
    let metadata = file.metadata().map_err(|error| {
        format!("Project checks unavailable: a manifest could not be inspected ({error}).")
    })?;
    if !metadata.is_file() {
        return Ok(None);
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "Project checks unavailable: {} is unexpectedly large.",
            path.display()
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut bytes).map_err(|error| {
        format!("Project checks unavailable: a manifest could not be read ({error}).")
    })?;
    // Signed nanoseconds either side of the epoch; a file system without modified times
    // gives 0, and the size and the approval's own content binding still apply.
    let modified_nanos = metadata
        .modified()
        .ok()
        .map(
            |modified| match modified.duration_since(std::time::UNIX_EPOCH) {
                Ok(after) => after.as_nanos() as i128,
                Err(before) => -(before.duration().as_nanos() as i128),
            },
        )
        .unwrap_or(0);
    Ok(Some(Manifest {
        len: bytes.len() as u64,
        bytes,
        modified_nanos,
    }))
}

#[cfg(feature = "mutation")]
struct ProcessResult {
    exit_code: Option<i32>,
    duration_ms: u64,
    stdout: String,
    stderr: String,
    output_truncated: bool,
    timed_out: bool,
}

#[cfg(all(feature = "mutation", windows))]
fn run_bounded_process(root: &Path, spec: &CommandSpec) -> Result<ProcessResult, String> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    static CHECK_LOCK: Mutex<()> = Mutex::new(());
    let _guard = CHECK_LOCK.try_lock().map_err(|_| {
        "Another project check is already running. Wait for it to finish.".to_string()
    })?;

    struct Job(HANDLE);
    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return Err(format!(
            "Couldn't set up the time and memory limits for the project test: {}.",
            std::io::Error::last_os_error()
        ));
    }
    let job = Job(handle);
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_JOB_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = CHECK_PROCESS_LIMIT;
    limits.JobMemoryLimit = (CHECK_MEMORY_LIMIT_MIB * 1024 * 1024) as usize;
    let configured = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if configured == 0 {
        return Err(format!(
            "Couldn't set up the time and memory limits for the project test: {}.",
            std::io::Error::last_os_error()
        ));
    }

    let inherited = [
        "PATHEXT",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
    ]
    .into_iter()
    .filter_map(|name| std::env::var_os(name).map(|value| (name, value)))
    .collect::<Vec<_>>();
    let mut command = Command::new(&spec.executable);
    command
        .args(&spec.args)
        .current_dir(root)
        .env_clear()
        .envs(inherited)
        .env("PATH", &spec.safe_path)
        .env("CI", "1")
        .env("NO_COLOR", "1")
        .env("CARGO_NET_OFFLINE", "true")
        .env("npm_config_offline", "true")
        .env("npm_config_audit", "false")
        .env("npm_config_fund", "false")
        .env("npm_config_update_notifier", "false")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Project code must not execute in the gap between CreateProcess and job assignment.
        // CREATE_SUSPENDED leaves the primary thread stopped until the Job Object owns it.
        .creation_flags(controlled_check_creation_flags());
    let started = Instant::now();
    let mut child = command.spawn().map_err(|error| {
        format!(
            "Project check could not start {} ({error}).",
            spec.definition.command_label
        )
    })?;
    let assigned = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) };
    if assigned == 0 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "The project test didn't run, because its time and memory limits couldn't be set: {}.",
            std::io::Error::last_os_error()
        ));
    }
    if let Err(error) = resume_suspended_process(&child) {
        let _ = unsafe { TerminateJobObject(job.0, 125) };
        let _ = child.wait();
        return Err(error);
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Project check stdout could not be captured.".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Project check stderr could not be captured.".to_string())?;
    let (output_tx, output_rx) = std::sync::mpsc::channel();
    let stdout_tx = output_tx.clone();
    let stdout_thread = std::thread::spawn(move || {
        let _ = stdout_tx.send((true, read_limited(stdout)));
    });
    let stderr_thread = std::thread::spawn(move || {
        let _ = output_tx.send((false, read_limited(stderr)));
    });
    let deadline = started + Duration::from_secs(CHECK_TIMEOUT_SECONDS);
    let (exit_code, timed_out, job_already_terminated) = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("Project check status could not be read ({error})."))?
        {
            break (status.code(), false, false);
        }
        if Instant::now() >= deadline {
            let terminated = unsafe { TerminateJobObject(job.0, 124) };
            if terminated == 0 {
                let error = std::io::Error::last_os_error();
                let _ = child.kill();
                return Err(format!(
                    "The project test ran out of time, and Code Hangar couldn't stop everything it started ({error})."
                ));
            }
            let status = child.wait().map_err(|error| {
                format!("Timed-out project check could not be reaped ({error}).")
            })?;
            break (status.code(), true, true);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // The primary program may exit after spawning an in-job descendant that
    // inherited stdout or stderr. End the complete job before waiting for EOF;
    // otherwise the pipe-reader joins could bypass the wall timeout forever.
    if !job_already_terminated && unsafe { TerminateJobObject(job.0, 0) } == 0 {
        return Err(format!(
            "The project check ended, but Code Hangar couldn't stop everything it started ({}).",
            std::io::Error::last_os_error()
        ));
    }
    let drain_deadline = Instant::now() + Duration::from_secs(OUTPUT_DRAIN_GRACE_SECONDS);
    let mut stdout_result = None;
    let mut stderr_result = None;
    while stdout_result.is_none() || stderr_result.is_none() {
        let remaining = drain_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(
                "The project check ended, but one of its output pipes did not close. Everything it started was stopped."
                    .to_string(),
            );
        }
        match output_rx.recv_timeout(remaining) {
            Ok((true, output)) => stdout_result = Some(output),
            Ok((false, output)) => stderr_result = Some(output),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err(
                    "The project check ended, but one of its output pipes did not close. Everything it started was stopped."
                        .to_string(),
                );
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("A project-check output reader stopped unexpectedly.".to_string());
            }
        }
    }
    stdout_thread
        .join()
        .map_err(|_| "Project check stdout reader failed.".to_string())?;
    stderr_thread
        .join()
        .map_err(|_| "Project check stderr reader failed.".to_string())?;
    let Some((stdout_bytes, stdout_truncated)) = stdout_result else {
        return Err("The project-check stdout result was unavailable.".to_string());
    };
    let Some((stderr_bytes, stderr_truncated)) = stderr_result else {
        return Err("The project-check stderr result was unavailable.".to_string());
    };
    Ok(ProcessResult {
        exit_code,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        output_truncated: stdout_truncated || stderr_truncated,
        timed_out,
    })
}

#[cfg(all(feature = "mutation", windows))]
fn controlled_check_creation_flags() -> u32 {
    use windows_sys::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    };
    CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS | CREATE_SUSPENDED
}

#[cfg(all(feature = "mutation", windows))]
fn resume_suspended_process(child: &std::process::Child) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    struct Handle(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(format!(
            "Project check could not inspect its suspended process: {}.",
            std::io::Error::last_os_error()
        ));
    }
    let snapshot = Handle(snapshot);
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Thread32First(snapshot.0, &mut entry) } != 0;
    while found {
        if entry.th32OwnerProcessID == child.id() {
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(format!(
                    "Project check could not open its suspended thread: {}.",
                    std::io::Error::last_os_error()
                ));
            }
            let thread = Handle(thread);
            let previous_count = unsafe { ResumeThread(thread.0) };
            if previous_count == u32::MAX {
                return Err(format!(
                    "Project check could not resume inside its resource boundary: {}.",
                    std::io::Error::last_os_error()
                ));
            }
            return Ok(());
        }
        found = unsafe { Thread32Next(snapshot.0, &mut entry) } != 0;
    }
    Err(
        "Project check could not find its suspended primary thread; nothing was executed."
            .to_string(),
    )
}

#[cfg(all(feature = "mutation", windows))]
fn read_limited(mut reader: impl std::io::Read) -> (Vec<u8>, bool) {
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 8192];
    let mut truncated = false;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let remaining = OUTPUT_LIMIT_BYTES.saturating_sub(retained.len());
        if remaining > 0 {
            retained.extend_from_slice(&buffer[..read.min(remaining)]);
        }
        if read > remaining {
            truncated = true;
        }
    }
    (retained, truncated)
}

#[cfg(all(feature = "mutation", not(windows)))]
fn run_bounded_process(_root: &Path, _spec: &CommandSpec) -> Result<ProcessResult, String> {
    Err("Controlled project checks are currently available only on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn unused_unpinnable_path_entries_are_excluded_before_and_after_the_executable() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let tools = temp.path().join("tools");
        let unavailable = temp.path().join("unavailable");
        for directory in [&project, &tools, &unavailable] {
            fs::create_dir(directory).unwrap();
        }
        let executable = tools.join("check-tool.exe");
        fs::write(&executable, b"reviewed executable bytes").unwrap();

        for entries in [[&unavailable, &tools], [&tools, &unavailable]] {
            let raw_path = std::env::join_paths(entries).unwrap();
            let resolved = resolve_controlled_executable_with_path(
                &project,
                "check-tool.exe",
                &raw_path,
                |directory| {
                    if directory == unavailable {
                        Err("injected directory pin refusal".to_string())
                    } else {
                        pin_directory_ancestor_chains([directory])
                    }
                },
            )
            .unwrap()
            .unwrap();
            assert_eq!(resolved.path, executable);
            assert_eq!(
                std::env::split_paths(&resolved.safe_path).collect::<Vec<_>>(),
                vec![tools.clone()],
                "an unpinnable directory must not remain available to child lookup"
            );
        }
    }

    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn unpinnable_selected_executable_refuses_without_falling_back() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let unavailable = temp.path().join("unavailable");
        let fallback = temp.path().join("fallback");
        for directory in [&project, &unavailable, &fallback] {
            fs::create_dir(directory).unwrap();
        }
        for directory in [&unavailable, &fallback] {
            fs::write(directory.join("check-tool.exe"), b"executable bytes").unwrap();
        }
        let raw_path = std::env::join_paths([&unavailable, &fallback]).unwrap();
        let error = resolve_controlled_executable_with_path(
            &project,
            "check-tool.exe",
            &raw_path,
            |directory| {
                if directory == unavailable {
                    Err("selected executable directory cannot be pinned".to_string())
                } else {
                    pin_directory_ancestor_chains([directory])
                }
            },
        )
        .err()
        .unwrap();
        assert_eq!(error, "selected executable directory cannot be pinned");
    }

    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn project_process_cannot_execute_before_job_assignment_and_resume() {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use std::time::Duration;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};

        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("project-code-ran");
        let mut command = Command::new("powershell.exe");
        command
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[IO.File]::WriteAllText($env:CODEHANGAR_SUSPEND_MARKER, 'ran')",
            ])
            .env("CODEHANGAR_SUSPEND_MARKER", &marker)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(controlled_check_creation_flags());
        let mut child = command.spawn().unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            !marker.exists(),
            "the project command executed while its primary thread should be suspended"
        );

        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        assert!(!job.is_null());
        let assigned = unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) };
        if assigned == 0 {
            let _ = child.kill();
            let _ = child.wait();
            unsafe { CloseHandle(job) };
            panic!(
                "test process could not be assigned: {}",
                std::io::Error::last_os_error()
            );
        }
        resume_suspended_process(&child).unwrap();
        let status = child.wait().unwrap();
        unsafe { CloseHandle(job) };
        assert!(status.success());
        assert!(
            marker.exists(),
            "the command did not run after explicit resume"
        );
    }

    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn pinned_directory_chain_blocks_an_ancestor_swap_until_release() {
        let temp = tempfile::tempdir().unwrap();
        let outer = temp.path().join("outer");
        let leaf = outer.join("project");
        let renamed = temp.path().join("renamed-outer");
        fs::create_dir_all(&leaf).unwrap();

        let pins = pin_directory_ancestor_chains([leaf.as_path()]).unwrap();
        let error = fs::rename(&outer, &renamed).unwrap_err();
        assert!(error.raw_os_error().is_some(), "{error}");
        assert!(leaf.is_dir());

        drop(pins);
        fs::rename(&outer, &renamed).unwrap();
        assert!(renamed.join("project").is_dir());
    }

    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn inherited_output_pipe_descendant_cannot_outlive_the_bounded_run() {
        let _serial = CONTROLLED_CHECK_TEST_SERIAL.lock().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let system32 = system_root.join("System32");
        let powershell = system32
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let cmd = system32.join("cmd.exe");
        let script = temp.path().join("spawn-descendant.cmd");
        fs::write(
            &script,
            format!(
                "@echo primary\r\n@start \"\" /b \"{}\" -NoLogo -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 30\"\r\n@exit /b 0\r\n",
                powershell.display()
            ),
        )
        .unwrap();
        let safe_path =
            std::env::join_paths([system32.clone(), powershell.parent().unwrap().to_path_buf()])
                .unwrap();
        let spec = |args: Vec<String>, label: &str| CommandSpec {
            definition: ProjectCheckDefinition {
                id: "test:pipe".into(),
                label: label.into(),
                command_label: label.into(),
                manifest_path: "fixture".into(),
                fingerprint: "0".repeat(64),
                approved: true,
                approved_at: None,
                previous_approval_at: None,
                timeout_seconds: CHECK_TIMEOUT_SECONDS,
                memory_limit_mib: CHECK_MEMORY_LIMIT_MIB,
                process_limit: CHECK_PROCESS_LIMIT,
                risk_disclosure: RISK_DISCLOSURE.into(),
            },
            approval_fingerprint: "0".repeat(64),
            executable: cmd.clone(),
            executable_volume_id: String::new(),
            executable_inode_key: String::new(),
            executable_hash: String::new(),
            safe_path: safe_path.clone(),
            args,
        };

        let started = std::time::Instant::now();
        let first = run_bounded_process(
            temp.path(),
            &spec(
                vec![
                    "/d".into(),
                    "/c".into(),
                    script.to_string_lossy().into_owned(),
                ],
                "pipe descendant",
            ),
        )
        .unwrap();
        assert_eq!(first.exit_code, Some(0));
        assert!(started.elapsed() < std::time::Duration::from_secs(8));

        let second = run_bounded_process(
            temp.path(),
            &spec(
                vec!["/d".into(), "/c".into(), "echo next-run".into()],
                "next run",
            ),
        )
        .unwrap();
        assert_eq!(second.exit_code, Some(0));
        assert!(second.stdout.contains("next-run"));
    }

    #[test]
    fn percent_decodes_local_link_paths_without_touching_remote_urls() {
        assert_eq!(
            decode_link_path("docs/My%20File.md").as_deref(),
            Some("docs/My File.md")
        );
        assert!(decode_link_path("bad%2").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn local_links_reject_remote_prefixes_and_parent_escape_before_a_path_probe() {
        use std::cell::Cell;

        let root = Path::new(r"C:\local\project");
        let file = root.join("README.md");
        for target in [
            r"Z:/attacker/missing.md",
            r"C:relative.md",
            r"../outside.md",
            r"%2e%2e/outside.md",
            r"%5c%5cserver%5cshare%5csecret.md",
            r"/%2fserver/share/secret.md",
            r"%5c%5c%3f%5cUNC%5cserver%5cshare%5csecret.md",
        ] {
            let probes = Cell::new(0_u32);
            let problem = local_link_problem_with_probe(root, &file, target, |_| {
                probes.set(probes.get() + 1);
                true
            });
            assert_eq!(problem.as_deref(), Some(target), "target: {target}");
            assert_eq!(probes.get(), 0, "target was probed: {target}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn local_links_probe_only_a_lexical_child_of_the_project() {
        use std::cell::Cell;

        let root = Path::new(r"C:\local\project");
        let file = root.join("README.md");
        for target in ["docs/guide.md", "/docs/guide.md"] {
            let probes = Cell::new(0_u32);
            let problem = local_link_problem_with_probe(root, &file, target, |candidate| {
                probes.set(probes.get() + 1);
                assert_eq!(candidate, &root.join("docs").join("guide.md"));
                true
            });
            assert!(problem.is_none(), "target: {target}");
            assert_eq!(probes.get(), 1, "target was not probed once: {target}");
        }
    }

    #[test]
    fn check_identity_rejects_command_shaped_input() {
        #[cfg(feature = "mutation")]
        {
            assert!(validate_check_identity("npm:test", &"a".repeat(64)).is_ok());
            assert!(validate_check_identity("npm test && calc", &"a".repeat(64)).is_err());
            assert!(validate_check_identity("npm:test", "short").is_err());
        }
    }
}
