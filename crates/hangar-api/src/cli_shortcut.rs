//! "Open a tool here": starts one of the command-line tools a person has installed, in a
//! project's own folder, in a console window of its own.
//!
//! The rules this module keeps:
//!
//! - A tool is either one of the names Code Hangar knows ([`CLI_TOOLS`]) or a bare command
//!   name the person typed themselves. No executable path, no argument and no shell fragment
//!   can cross the webview boundary, so nothing a file, an AI answer or a web page says can
//!   become a command.
//! - Each project keeps its own list of tools, in the person's order, and the one it used last
//!   is offered first. Adding, removing and looking again never install, uninstall or change
//!   anything about the tools themselves.
//! - The project folder travels to Windows as the child's **working directory**, never as text
//!   on a command line. Spaces, `&`, `^` and quotes in a folder name therefore cannot change
//!   what runs.
//! - The tool is the person's own program. Code Hangar starts it and stops there: nothing is
//!   captured, read, logged or waited on, and none of its output is shown in Code Hangar.
//! - Nothing here adds network capability. The tool itself may use the internet; that is the
//!   tool's business and the person's choice, and the copy says so.

#[cfg(windows)]
use serde::Serialize;
#[cfg(windows)]
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{to_message, AppState};

/// The tools Code Hangar knows by name, in the order they are offered to someone who has never
/// chosen one. Each id is also the command a person would type in a command prompt.
///
/// Owner decision of 27 Nov 2026: only the command-line tools installed and used on the owner's
/// PC stay named here. The names were audited against each product's own documentation on
/// 2 October 2026 (`the supported CLI command table`); 17 others were removed since (Gemini CLI
/// and Cline with their AI entries, then Cursor CLI, GitHub Copilot CLI, Grok CLI, Droid CLI,
/// Junie CLI, TraeCode CLI, Jules Tools, Auggie CLI, Crush, Amp, Goose, Aider, Open
/// Interpreter, ShellGPT and GPTMe). A project that saved one of those keeps it as a name the
/// person typed, and anyone can still add a tool by its command name. Deliberately absent as
/// well: names too generic to be safe as a bare command (`agent`, `cn`, `i`, `q`), and tools
/// that only work inside WSL (Plandex, Kiro CLI, OpenHands), which a console started here could
/// never run.
///
/// The first two labels say **CLI** on purpose: this shortcut
/// starts the command-line tool, and both products also have a desktop app of their own, so
/// "Codex CLI" and "Claude Code CLI" are what the person is about to get. Everywhere else the
/// app keeps the names it uses for the AI entries themselves (ChatGPT, Claude Code).
pub const CLI_TOOLS: [(&str, &str); 6] = [
    ("codex", "Codex CLI"),
    ("claude", "Claude Code CLI"),
    ("opencode", "OpenCode"),
    ("omp", "Oh My Pi"),
    ("qwen", "Qwen Code"),
    ("kimi", "Kimi Code"),
];

/// The extensions Windows tries for a bare command name, in order, when `PATHEXT` is unset.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Where tools land when they are installed but not on `PATH`: the package managers' own
/// folders, relative to the person's profile. Looking here is what lets Code Hangar recognise a
/// tool a command prompt would only find after a restart.
const KNOWN_TOOL_FOLDERS: [&str; 9] = [
    r"AppData\Roaming\npm",
    r"AppData\Local\Programs",
    r"AppData\Local\pnpm",
    r".local\bin",
    r".bun\bin",
    r".cargo\bin",
    r"scoop\shims",
    r".volta\bin",
    r".deno\bin",
];

/// One tool a project's shortcut can start, with whether this PC can find it right now.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliToolOption {
    pub id: String,
    pub label: String,
    /// True when the command resolves on this PC, on the safe absolute entries of `PATH` or in
    /// one of the known folders.
    /// The shortcut opens only a program resolved and verified at confirmation time.
    pub found: bool,
    /// The exact program Code Hangar would pin and start, for the person to recognise.
    pub path: Option<String>,
    /// True when more than one safe local program on this PC answers to the name.
    pub multiple: bool,
    /// True when the person typed this name themselves, so Code Hangar knows nothing about it.
    pub custom: bool,
    /// True when this project's shortcut offers it.
    pub chosen: bool,
}

/// Everything the shortcut needs to draw itself for one project.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliShortcutState {
    /// Every tool Code Hangar knows, plus any name this project added itself.
    pub options: Vec<CliToolOption>,
    /// This project's tools, in its own order, with the last used one first.
    pub chosen: Vec<CliToolOption>,
    /// The tool the main button starts, when the project has one.
    pub primary_id: Option<String>,
}

/// What was opened, so the app can say it in the status line.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliSessionOpened {
    pub id: String,
    pub label: String,
    pub folder: String,
}

fn tool(id: &str) -> Option<(&'static str, &'static str)> {
    CLI_TOOLS.iter().copied().find(|(name, _)| *name == id)
}

/// A tool id is a plain command name: letters, digits, dot, dash, underscore. Anything else
/// (a path, a quote, a shell operator) is refused before it could reach a command line.
fn safe_command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// How a tool is shown: the name the app knows, or the typed name as it is.
fn label_for(id: &str) -> String {
    match tool(id) {
        Some((_, label)) => label.to_string(),
        None => id.to_string(),
    }
}

/// The first match, which is what `cmd` would start. The tests state that rule on its own; the
/// running code uses [`resolve_commands`], so it can also say when a name is ambiguous.
#[cfg(test)]
fn resolve_command(
    name: &str,
    folders: &[String],
    pathext_var: Option<&str>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    resolve_commands(name, folders, pathext_var, exists)
        .into_iter()
        .next()
}

fn resolve_commands(
    name: &str,
    folders: &[String],
    pathext_var: Option<&str>,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if !safe_command_name(name) {
        return found;
    }
    let pathext = pathext_var
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_PATHEXT);
    // PATHEXT is inherited process state.  Restrict it to the four executable
    // forms cmd.exe itself supports without invoking a file association.  An
    // injected `.JS`, `.PY`, document extension, or empty extension must never
    // turn this shortcut into an association-based launcher.
    let mut extensions: Vec<String> = pathext
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .filter(|value| matches!(value.as_str(), ".com" | ".exe" | ".bat" | ".cmd"))
        .collect();
    extensions.dedup();
    for folder in folders {
        let folder = folder.trim().trim_matches('"');
        if folder.is_empty() {
            continue;
        }
        let folder = Path::new(folder);
        let name_extension = Path::new(name)
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()).to_ascii_lowercase());
        let candidates = if name_extension
            .as_ref()
            .is_some_and(|name_extension| extensions.contains(name_extension))
        {
            vec![folder.join(name)]
        } else {
            extensions
                .iter()
                .map(|extension| folder.join(format!("{name}{extension}")))
                .collect()
        };
        for candidate in candidates {
            if exists(&candidate) {
                found.push(candidate);
                break;
            }
        }
    }
    found
}

/// Every safe PATH folder, plus the known local installation folders.
fn tool_folders(path_folders: &[String], project_folder: Option<&Path>) -> Vec<String> {
    let mut folders = path_folders.to_vec();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    for relative in KNOWN_TOOL_FOLDERS {
        if let Some(folder) = home.as_ref().map(|home| home.join(relative)) {
            if let Some(folder) = safe_cli_search_folder(&folder, project_folder) {
                folders.push(folder.to_string_lossy().to_string());
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let programs = PathBuf::from(local).join("Programs");
        if safe_cli_search_folder(&programs, project_folder).is_some() {
            // Tools installed by their own installer usually sit one folder deeper.
            if let Ok(entries) = std::fs::read_dir(&programs) {
                for entry in entries.flatten() {
                    if let Some(folder) = safe_cli_search_folder(&entry.path(), project_folder) {
                        folders.push(folder.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    folders
}

/// Only the absolute PATH folders passed to the child console. Relative entries would resolve
/// against the project folder there, so they must be excluded from both discovery and launch.
fn path_folders(project_folder: Option<&Path>) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        #[cfg(windows)]
        let entries = safe_path_entries(&path, project_folder);
        #[cfg(not(windows))]
        let entries = {
            let _ = project_folder;
            std::env::split_paths(&path).collect::<Vec<_>>()
        };
        for folder in entries {
            folders.push(folder.to_string_lossy().to_string());
        }
    }
    folders
}

#[cfg(windows)]
fn safe_path_entries(path: &OsStr, project_folder: Option<&Path>) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter_map(|folder| safe_cli_search_folder(&folder, project_folder))
        .collect()
}

#[cfg(windows)]
fn path_is_within_project(path: &Path, project: &Path) -> bool {
    crate::local_path_is_within(path, project)
}

#[cfg(windows)]
fn path_has_project_ancestor_by_identity(path: &Path, project: &Path) -> bool {
    let project_identity = hangar_fs::inspect_path_identity(project);
    let (Some(project_volume), Some(project_inode)) = (
        project_identity.volume_id.as_ref(),
        project_identity.inode_key.as_ref(),
    ) else {
        return false;
    };
    path.ancestors().any(|ancestor| {
        let identity = hangar_fs::inspect_path_identity(ancestor);
        identity.volume_id.as_ref() == Some(project_volume)
            && identity.inode_key.as_ref() == Some(project_inode)
    })
}

/// No path entry may resolve to a remote or substituted drive, through a reparse directory, or
/// into this project. That same directory list feeds detection and the child's PATH.
#[cfg(windows)]
fn safe_cli_search_folder(folder: &Path, project_folder: Option<&Path>) -> Option<PathBuf> {
    if !folder.is_absolute()
        || folder.as_os_str().to_string_lossy().contains('"')
        || crate::validate_external_local_drive(folder).is_err()
        || hangar_fs::validate_local_scan_root(folder).is_err()
    {
        return None;
    }
    let plain = crate::standalone_doc::plain_spelling(folder.to_path_buf()).ok()?;
    if let Some(project) = project_folder {
        if path_is_within_project(&plain, project) {
            return None;
        }
        if crate::validate_external_local_drive(project).is_ok()
            && hangar_fs::validate_local_scan_root(project).is_ok()
        {
            if let Ok(project_plain) = crate::standalone_doc::plain_spelling(project.to_path_buf())
            {
                if path_is_within_project(&plain, &project_plain)
                    || path_has_project_ancestor_by_identity(&plain, &project_plain)
                {
                    return None;
                }
            }
        }
    }
    Some(folder.to_path_buf())
}

#[cfg(not(windows))]
fn safe_cli_search_folder(folder: &Path, _project_folder: Option<&Path>) -> Option<PathBuf> {
    folder.is_dir().then(|| folder.to_path_buf())
}

/// A relative PATH entry is resolved against the console's current directory, which is the
/// project folder here. Do not pass such entries to the child: `.` or `bin` could otherwise
/// select a program supplied by the project instead of the person's installed tool.
#[cfg(windows)]
fn child_path(path: Option<&OsStr>, project_folder: &Path) -> OsString {
    let Some(path) = path else {
        return OsString::new();
    };
    std::env::join_paths(safe_path_entries(path, Some(project_folder))).unwrap_or_default()
}

/// One tool, as the picker shows it. `folders` is exactly the safe local search
/// order used by launch. `path_folders` is retained as a parameter so callers
/// build that order once; wrappers still receive the sanitized PATH separately.
fn option_for(
    id: &str,
    folders: &[String],
    _path_folders: &[String],
    pathext: Option<&str>,
    chosen: bool,
) -> CliToolOption {
    let found = resolve_commands(id, folders, pathext, &|path| path.is_file());
    CliToolOption {
        id: id.to_string(),
        label: label_for(id),
        found: !found.is_empty(),
        path: found.first().map(|path| path.to_string_lossy().to_string()),
        multiple: found.len() > 1,
        custom: tool(id).is_none(),
        chosen,
    }
}

/// The tools to offer, and this project's own list with its last used one first.
fn chosen_tool_ids(state: &AppState, project_id: i64) -> Result<Vec<String>, String> {
    let db = state.db()?;
    let mut chosen_ids = db.project_cli_tools(project_id).map_err(to_message)?;
    // A project set up before the per-project list existed keeps the tool it had.
    if chosen_ids.is_empty() {
        if let Some(legacy) = db.cli_shortcut_value().map_err(to_message)? {
            let legacy = legacy.trim().to_string();
            if !legacy.is_empty() {
                chosen_ids.push(legacy);
            }
        }
    }
    if let Some(last) = db
        .project_cli_tool_last_used(project_id)
        .map_err(to_message)?
    {
        if let Some(index) = chosen_ids.iter().position(|id| id == &last) {
            let first = chosen_ids.remove(index);
            chosen_ids.insert(0, first);
        }
    }
    Ok(chosen_ids)
}

/// Whether opening a project's tool asks Windows again after the tool updates (on by default).
pub fn cli_ask_when_tool_updates(state: &AppState) -> Result<bool, String> {
    state
        .db()?
        .cli_ask_when_tool_updates_value()
        .map_err(to_message)
}

/// Turn "Ask again each time a tool updates" on or off. Either way the first opening of each
/// tool in each project still asks, and a different program always asks.
pub fn set_cli_ask_when_tool_updates(state: &AppState, enabled: bool) -> Result<bool, String> {
    let db = state.db()?;
    db.set_cli_ask_when_tool_updates(enabled)
        .map_err(to_message)?;
    db.cli_ask_when_tool_updates_value().map_err(to_message)
}

pub fn cli_shortcut_state(state: &AppState, project_id: i64) -> Result<CliShortcutState, String> {
    let chosen_ids = chosen_tool_ids(state, project_id)?;

    let project_folder = state
        .db()?
        .project_get(project_id)
        .map_err(to_message)?
        .map(|project| PathBuf::from(project.path));
    let path_folders = path_folders(project_folder.as_deref());
    let folders = tool_folders(&path_folders, project_folder.as_deref());
    let pathext = std::env::var("PATHEXT").ok();
    let mut option_ids: Vec<String> = CLI_TOOLS.iter().map(|(id, _)| (*id).to_string()).collect();
    for id in &chosen_ids {
        if !option_ids.contains(id) {
            option_ids.push(id.clone());
        }
    }
    let options: Vec<CliToolOption> = option_ids
        .iter()
        .map(|id| {
            let chosen = chosen_ids.contains(id);
            option_for(id, &folders, &path_folders, pathext.as_deref(), chosen)
        })
        .collect();
    let chosen: Vec<CliToolOption> = chosen_ids
        .iter()
        .map(|id| option_for(id, &folders, &path_folders, pathext.as_deref(), true))
        .collect();
    Ok(CliShortcutState {
        primary_id: chosen.first().map(|option| option.id.clone()),
        options,
        chosen,
    })
}

/// Resolve a requested tool against this project's own choices, including a tool carried over
/// from the old setting. Keep the saved spelling so a typed command name still works exactly as
/// the person added it. An IPC caller cannot turn an unchosen bare name into a launch.
fn chosen_tool_for_launch(
    state: &AppState,
    project_id: i64,
    requested: Option<String>,
) -> Result<String, String> {
    let chosen = chosen_tool_ids(state, project_id)?;
    let id = match requested
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => chosen
            .iter()
            .find(|chosen_id| chosen_id.eq_ignore_ascii_case(id))
            .cloned()
            .ok_or_else(|| {
                "Choose that tool for this project before opening it here. Nothing was opened."
                    .to_string()
            })?,
        None => chosen.first().cloned().ok_or_else(|| {
            "This project has no command-line tool yet. Choose one with Choose a command-line tool… on the project's page, then open it. Nothing was opened."
                .to_string()
        })?,
    };
    if !safe_command_name(&id) {
        return Err(
            "That isn't a command name Code Hangar can use. Nothing was opened.".to_string(),
        );
    }
    Ok(id)
}

/// Add a tool to one project: a name Code Hangar knows, or a bare command name the person
/// typed. Anything that is not a bare name is refused, in plain words.
pub fn cli_tool_add(
    state: &AppState,
    project_id: i64,
    tool_id: String,
) -> Result<CliShortcutState, String> {
    let typed = tool_id.trim();
    if !safe_command_name(typed) {
        return Err(
            "That isn't a command name Code Hangar can use. Type just the tool's name, with no folders, spaces or punctuation beyond a dot, a dash or an underscore. Nothing was added."
                .to_string(),
        );
    }
    let db = state.db()?;
    let existing = db.project_cli_tools(project_id).map_err(to_message)?;
    // A command prompt reads names without case, so `Claude` and `claude` are one program. A
    // name the app already knows is stored under the name the app uses, and a name this project
    // already has is not added twice.
    let name = CLI_TOOLS
        .iter()
        .map(|(id, _)| *id)
        .find(|id| id.eq_ignore_ascii_case(typed))
        .map(|id| id.to_string())
        .or_else(|| {
            existing
                .iter()
                .find(|id| id.eq_ignore_ascii_case(typed))
                .cloned()
        })
        .unwrap_or_else(|| typed.to_string());
    // A project that still carries the tool chosen before per-project lists existed keeps it:
    // the fallback would otherwise drop it the moment a second tool is added.
    if existing.is_empty() {
        if let Some(legacy) = db.cli_shortcut_value().map_err(to_message)? {
            let legacy = legacy.trim();
            if !legacy.is_empty()
                && !legacy.eq_ignore_ascii_case(&name)
                && safe_command_name(legacy)
            {
                db.project_cli_tool_add(project_id, legacy)
                    .map_err(to_message)?;
            }
        }
    }
    db.project_cli_tool_add(project_id, &name)
        .map_err(to_message)?;
    cli_shortcut_state(state, project_id)
}

/// Take a tool off one project. Nothing is uninstalled and the tool's own settings are not
/// touched.
pub fn cli_tool_remove(
    state: &AppState,
    project_id: i64,
    tool_id: String,
) -> Result<CliShortcutState, String> {
    let name = tool_id.trim();
    let db = state.db()?;
    db.project_cli_tool_remove(project_id, name)
        .map_err(to_message)?;
    // The tool a project carried over from before per-project lists existed lives in one setting,
    // not in the table: taking it off this project has to clear that too, or it would come back.
    if let Some(legacy) = db.cli_shortcut_value().map_err(to_message)? {
        if legacy.trim().eq_ignore_ascii_case(name) {
            db.set_cli_shortcut(None).map_err(to_message)?;
        }
    }
    cli_shortcut_state(state, project_id)
}

/// The folder a tool may be started in: a folder on a drive of this PC that is there now.
fn cli_folder(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    let folder = PathBuf::from(trimmed);
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return Err(
            "Code Hangar opens a tool only inside a folder on this PC's own drives, not on a network path. Nothing was opened."
                .to_string(),
        );
    }
    crate::validate_external_local_drive(&folder)
        .map_err(|reason| format!("{reason} Nothing was opened."))?;
    let unsafe_folder = || {
        "Code Hangar can't start a tool inside a linked, junction, online-only or inaccessible project folder. Nothing was opened."
            .to_string()
    };
    // Check ancestors before even asking whether the final folder exists: a missing path under
    // a junction must not send this probe to the junction's target.
    hangar_fs::validate_local_content_ancestors(&folder).map_err(|_| unsafe_folder())?;
    match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "Code Hangar can't open this project's folder, because it isn't there any more ({trimmed}). Check it in Settings › Project folders. Nothing was opened."
            ));
        }
        Err(_) => return Err(unsafe_folder()),
        Ok(_) => {}
    }
    hangar_fs::validate_local_scan_root(&folder).map_err(|_| unsafe_folder())?;
    Ok(folder)
}

/// The exact program and arguments Windows is given. Kept apart from the spawn
/// so tests can read them back without starting anything. Executables are
/// launched directly. Batch wrappers need cmd.exe, but receive one quoted,
/// absolute, already-pinned path rather than a bare name that PATH can resolve
/// again after confirmation.
#[cfg(windows)]
fn cli_command(folder: &Path, program: &Path) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;

    // A console window of its own. This is the one place in Code Hangar that asks for a visible
    // window; every other helper it starts is hidden.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    let extension = program
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            "The selected tool has no safe executable extension. Nothing was opened.".to_string()
        })?;
    let mut line = match extension.as_str() {
        "exe" | "com" => Command::new(program),
        "cmd" | "bat" => {
            let mut command = Command::new(crate::windows_system_binary("cmd.exe")?);
            command.args(["/D", "/V:OFF", "/S", "/K"]);
            // cmd.exe parses the raw process command line itself rather than
            // CommandLineToArgvW. Supply its required `""path""` envelope as a
            // raw final fragment; normal Command::arg escaping would turn the
            // inner quotes into literal backslash-quote text.
            command.raw_arg(batch_program_command_arg(program)?);
            command
        }
        _ => {
            return Err(
                "The selected tool is not an EXE, COM, CMD or BAT program. Nothing was opened."
                    .to_string(),
            )
        }
    };
    line.current_dir(folder)
        // Keep both cmd's implicit current-directory search and inherited relative PATH entries
        // from resolving a tool inside the project folder.
        .env("NoDefaultCurrentDirectoryInExePath", "1")
        .env(
            "PATH",
            child_path(std::env::var_os("PATH").as_deref(), folder),
        )
        .env("PATHEXT", DEFAULT_PATHEXT)
        .creation_flags(CREATE_NEW_CONSOLE);
    Ok(line)
}

#[cfg(windows)]
fn batch_program_command_arg(program: &Path) -> Result<String, String> {
    let text = program.to_str().ok_or_else(|| {
        "The selected tool path cannot be represented safely. Nothing was opened.".to_string()
    })?;
    // Percent expansion happens even inside cmd.exe quotes. Refuse that
    // uncommon spelling rather than letting `%NAME%` change the exact
    // approved path. Quotes cannot occur in Windows filenames; control
    // characters would alter the command layout.
    if text.contains('%') || text.contains('"') || text.chars().any(char::is_control) {
        return Err(
            "The selected batch-tool path contains characters cmd.exe cannot bind safely. Nothing was opened."
                .to_string(),
        );
    }
    Ok(format!("\"\"{text}\"\""))
}

#[derive(Debug, PartialEq, Eq)]
struct CliLaunchTarget {
    id: String,
    label: String,
    folder: PathBuf,
    #[cfg(windows)]
    folder_volume_id: String,
    #[cfg(windows)]
    folder_inode_key: String,
    #[cfg(windows)]
    program: PathBuf,
    #[cfg(windows)]
    program_volume_id: String,
    #[cfg(windows)]
    program_inode_key: String,
}

struct PreparedCliLaunch {
    target: CliLaunchTarget,
    #[cfg(windows)]
    _folder_handle: std::fs::File,
    #[cfg(windows)]
    _program_handle: std::fs::File,
}

fn checked_cli_launch_target(
    state: &AppState,
    project_id: i64,
    tool_id: Option<String>,
) -> Result<PreparedCliLaunch, String> {
    let project = state
        .db()?
        .project_get(project_id)
        .map_err(to_message)?
        .ok_or_else(|| {
            "That project is no longer in Code Hangar. Nothing was opened.".to_string()
        })?;
    let id = chosen_tool_for_launch(state, project_id, tool_id)?;
    let label = label_for(&id);
    let folder = cli_folder(&project.path)?;
    #[cfg(windows)]
    {
        let (folder_handle, folder_volume_id, folder_inode_key) = pin_cli_object(&folder, true)?;
        let (program, program_handle, program_volume_id, program_inode_key) =
            resolve_and_pin_cli_program(&id, &folder)?;
        // Build validation now as well as after confirmation, so an unsafe
        // batch path is never displayed as if it could be launched exactly.
        let _ = cli_command(&folder, &program)?;
        Ok(PreparedCliLaunch {
            target: CliLaunchTarget {
                id,
                label,
                folder,
                folder_volume_id,
                folder_inode_key,
                program,
                program_volume_id,
                program_inode_key,
            },
            _folder_handle: folder_handle,
            _program_handle: program_handle,
        })
    }
    #[cfg(not(windows))]
    {
        Ok(PreparedCliLaunch {
            target: CliLaunchTarget { id, label, folder },
        })
    }
}

#[cfg(windows)]
fn resolve_and_pin_cli_program(
    id: &str,
    project_folder: &Path,
) -> Result<(PathBuf, std::fs::File, String, String), String> {
    let path_folders = path_folders(Some(project_folder));
    let folders = tool_folders(&path_folders, Some(project_folder));
    let pathext = std::env::var("PATHEXT").ok();
    let program = resolve_commands(id, &folders, pathext.as_deref(), &|path| path.is_file())
        .into_iter()
        .next()
        .ok_or_else(|| {
            format!(
                "Code Hangar couldn't find an exact safe local program for {}. Check the tool installation or choose Look again. Nothing was opened.",
                label_for(id)
            )
        })?;
    let (handle, volume_id, inode_key) = pin_cli_object(&program, false)?;
    Ok((program, handle, volume_id, inode_key))
}

/// Open and identify the exact project directory/program with no delete
/// sharing. A program additionally refuses write sharing, so it cannot be
/// edited or replaced between the native approval and CreateProcess/cmd read.
#[cfg(windows)]
fn pin_cli_object(path: &Path, directory: bool) -> Result<(std::fs::File, String, String), String> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT,
    };

    crate::validate_external_local_drive(path).map_err(|_| {
        "The selected tool or project folder is no longer on a direct local drive. Nothing was opened."
            .to_string()
    })?;
    let identity = if directory {
        hangar_fs::validate_local_scan_root(path)
            .map(|_| hangar_fs::inspect_path_identity(path))
    } else {
        hangar_fs::validate_local_content_path(path)
    }
    .map_err(|_| {
        "The selected tool or project folder is linked, online-only or inaccessible. Nothing was opened."
            .to_string()
    })?;
    let (Some(volume_id), Some(inode_key)) =
        (identity.volume_id.clone(), identity.inode_key.clone())
    else {
        return Err(
            "Code Hangar couldn't verify the selected tool or project folder identity. Nothing was opened."
                .to_string(),
        );
    };
    if identity.inaccessible || identity.is_reparse {
        return Err(
            "The selected tool or project folder is linked, online-only or inaccessible. Nothing was opened."
                .to_string(),
        );
    }

    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_TRAVERSE: u32 = 0x0000_0020;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = std::fs::OpenOptions::new();
    if directory {
        options
            .access_mode(FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            );
    } else {
        options
            .access_mode(GENERIC_READ | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    }
    let handle = options.open(path).map_err(|_| {
        "The selected tool or project folder couldn't be pinned safely. Close any installer using it and try again. Nothing was opened."
            .to_string()
    })?;
    let mut opened = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: File owns a valid handle and `opened` is a writable fixed-size
    // structure for GetFileInformationByHandle.
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle() as _, &mut opened) } == 0 {
        return Err(
            "Code Hangar couldn't verify the selected tool or project folder handle. Nothing was opened."
                .to_string(),
        );
    }
    let opened_inode = ((opened.nFileIndexHigh as u64) << 32) | opened.nFileIndexLow as u64;
    let opened_is_directory = opened.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if opened.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || opened_is_directory != directory
        || opened.dwVolumeSerialNumber.to_string() != volume_id
        || opened_inode.to_string() != inode_key
    {
        return Err(
            "The selected tool or project folder changed while it was being verified. Nothing was opened."
                .to_string(),
        );
    }
    crate::validate_external_local_drive(path).map_err(|_| {
        "The selected tool or project folder drive mapping changed. Nothing was opened.".to_string()
    })?;
    let after = hangar_fs::inspect_path_identity(path);
    if after.inaccessible
        || after.is_reparse
        || after.volume_id.as_deref() != Some(volume_id.as_str())
        || after.inode_key.as_deref() != Some(inode_key.as_str())
    {
        return Err(
            "The selected tool or project folder changed while it was being verified. Nothing was opened."
                .to_string(),
        );
    }
    Ok((handle, volume_id, inode_key))
}

#[cfg(windows)]
fn dialog_safe_path(path: &Path) -> String {
    use std::fmt::Write;

    let mut safe = String::new();
    for character in path.to_string_lossy().chars() {
        // The folder comes from the database. Keep direction controls and line breaks from
        // changing the meaning or layout of the Windows confirmation.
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

#[cfg(windows)]
fn confirm_cli_launch(target: &CliLaunchTarget) -> Result<bool, String> {
    // A compromised webview may issue IPC calls repeatedly. Only one native choice is pending; a
    // second call is refused rather than queuing another prompt behind the first. The slot is the
    // program-wide one, shared with every other native question, so a tool-opening question can
    // never appear on top of a destructive one.
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another tool-opening confirmation is already open. Nothing was opened.".to_string()
    })?;

    let title = "Code Hangar: open a command-line tool in this project?";
    // When an AI app caused this question, the person didn't ask for it: say so.
    let closing = if hangar_core::ai_caused_questions() {
        format!(
            "{} asked to open it. Choose Yes only if you want it opened. No opens nothing.",
            crate::safe_export::ai_asker_label()
        )
    } else {
        "Choose Yes only if you just asked for this in Code Hangar. No opens nothing.".to_string()
    };
    let base = format!(
        "Open {} in a command prompt, inside this project's folder?\n\nTool: {}\nCommand: {}\nProgram: {}\nFolder: {}\n\nThe tool runs with your own permissions. It can read or change files in this folder and may use the internet. Code Hangar doesn't watch or undo what it does.\n\n{closing}",
        target.label,
        target.label,
        target.id,
        dialog_safe_path(&target.program),
        dialog_safe_path(&target.folder),
    );
    // A question an AI app caused: a quick Yes is asked again (`guarded_yes`).
    hangar_core::guarded_yes(|asked_again| {
        let text = if asked_again {
            format!("{base}\n\n{}", hangar_core::QUICK_YES_AGAIN)
        } else {
            base.clone()
        };
        crate::native_question::ask_yes_no(title, &text)?.ok_or_else(|| {
            "Windows couldn't show the tool confirmation. Nothing was opened.".to_string()
        })
    })
}

/// What the person approved when they said Yes for a project's tool: the exact program,
/// and, while "Ask again each time a tool updates" is on, also its file identity, size and
/// date, so an updated program asks again. Off, only the program's path counts.
#[cfg(windows)]
fn approved_program_key(target: &CliLaunchTarget, ask_when_updated: bool) -> String {
    let path = target.program.to_string_lossy().to_lowercase();
    if !ask_when_updated {
        return format!("path:{path}");
    }
    let (bytes, modified) = std::fs::metadata(&target.program)
        .map(|metadata| {
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            (metadata.len(), modified)
        })
        .unwrap_or((0, 0));
    format!(
        "program:{path}|{}:{}|{bytes}|{modified}",
        target.program_volume_id, target.program_inode_key
    )
}

/// Ask Windows only the first time a project opens a tool, and again when the tool's program
/// changed (unless the person turned that off). Returns the key to record after a Yes, or
/// `None` when this exact program was already approved for this project.
#[cfg(windows)]
fn confirm_unless_already_approved(
    state: &AppState,
    project_id: i64,
    target: &CliLaunchTarget,
    confirm: impl FnOnce(&CliLaunchTarget) -> Result<bool, String>,
) -> Result<Option<String>, String> {
    let db = state.db()?;
    let ask_when_updated = db.cli_ask_when_tool_updates_value().map_err(to_message)?;
    let key = approved_program_key(target, ask_when_updated);
    let approved = db
        .project_cli_tool_approved_program(project_id, &target.id)
        .map_err(to_message)?;
    if approved.as_deref() == Some(key.as_str()) {
        return Ok(None);
    }
    if !confirm(target)? {
        return Err("Tool opening was cancelled. Nothing was opened.".to_string());
    }
    Ok(Some(key))
}

fn open_project_cli_session_with_confirmation(
    state: &AppState,
    project_id: i64,
    tool_id: Option<String>,
    confirm: impl FnOnce(&CliLaunchTarget) -> Result<bool, String>,
) -> Result<CliSessionOpened, String> {
    let before = checked_cli_launch_target(state, project_id, tool_id.clone())?;

    #[cfg(windows)]
    {
        let newly_approved =
            confirm_unless_already_approved(state, project_id, &before.target, confirm)?;
        // The person approved the displayed name, exact program and folder.
        // Keep the first pair of handles alive while re-reading settings and
        // resolution; those handles block replacement during the dialog. The
        // second resolution catches a newly inserted earlier PATH candidate.
        let after = checked_cli_launch_target(state, project_id, tool_id)?;
        if after.target != before.target {
            return Err("The tool or project folder changed while confirmation was open. Check it and try again. Nothing was opened.".to_string());
        }
        let opened = CliSessionOpened {
            id: after.target.id.clone(),
            label: after.target.label.clone(),
            folder: after.target.folder.to_string_lossy().to_string(),
        };
        let mut command = cli_command(&after.target.folder, &after.target.program)?;

        // cmd.exe returns from CreateProcess before it necessarily opens a
        // CMD/BAT wrapper. Keep the exact program and project-directory handles
        // alive until the visible console closes. The guardian only waits to
        // release these leases: it captures no output and never stops the tool.
        let (lease_sender, lease_receiver) =
            std::sync::mpsc::sync_channel::<(std::process::Child, PreparedCliLaunch)>(1);
        std::thread::Builder::new()
            .name("code-hangar-cli-lease".to_string())
            .spawn(move || {
                if let Ok((mut child, _lease)) = lease_receiver.recv() {
                    let _ = child.wait();
                }
            })
            .map_err(|error| {
                format!(
                    "Windows couldn't prepare the protected tool launch ({error}). Nothing was opened."
                )
            })?;
        let child = command.spawn().map_err(|error| {
            format!(
                "Windows couldn't start {} ({error}). Nothing was opened.",
                after.target.label
            )
        })?;
        if let Err(error) = lease_sender.send((child, after)) {
            // The guardian could fail only after the process was created. Leak
            // the two safety handles until Code Hangar exits rather than
            // reopening a replacement window for the already-started command.
            let (_child, lease) = error.0;
            std::mem::forget(lease);
        }
        if let Ok(db) = state.db() {
            let _ = db.project_cli_tool_mark_used(project_id, &opened.id);
            if let Some(key) = &newly_approved {
                let _ = db.project_cli_tool_set_approved_program(project_id, &opened.id, key);
            }
        }
        Ok(opened)
    }
    #[cfg(not(windows))]
    {
        let _ = (before, tool_id, confirm);
        Err("Opening a tool in a project's folder works only on Windows.".to_string())
    }
}

/// Start one of a project's tools in that project's folder, in its own console window.
///
/// Launch requires one exact, direct-local program. Discovery is repeated at
/// click time, so a tool installed after the UI was drawn still works, while a
/// missing or ambiguous unsafe candidate fails before the native prompt.
pub fn open_project_cli_session(
    state: &AppState,
    project_id: i64,
    tool_id: Option<String>,
) -> Result<CliSessionOpened, String> {
    open_project_cli_session_with_confirmation(state, project_id, tool_id, |target| {
        #[cfg(windows)]
        {
            confirm_cli_launch(target)
        }
        #[cfg(not(windows))]
        {
            let _ = target;
            Ok(false)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn fake_folders(entries: &[(&str, &[&str])]) -> (Vec<String>, HashSet<PathBuf>) {
        let mut folders = Vec::new();
        let mut files = HashSet::new();
        for (root, names) in entries {
            folders.push((*root).to_string());
            for name in *names {
                files.insert(PathBuf::from(root).join(name));
            }
        }
        (folders, files)
    }

    #[test]
    fn the_resolver_takes_the_first_folder_then_the_first_extension() {
        let (folders, files) = fake_folders(&[
            (r"C:\first", &["codex.cmd"]),
            (r"C:\second", &["codex.exe"]),
        ]);
        let exists = |candidate: &Path| files.contains(candidate);
        assert_eq!(
            resolve_command("codex", &folders, Some(".EXE;.CMD"), &exists),
            Some(PathBuf::from(r"C:\first\codex.cmd")),
            "the first folder wins, whatever the extension order"
        );
        assert_eq!(
            resolve_command("codex", &folders, Some(".EXE"), &exists),
            Some(PathBuf::from(r"C:\second\codex.exe")),
            "with .EXE only, the first folder has no match and the second one does"
        );
    }

    #[test]
    fn the_resolver_falls_back_to_windows_own_extension_list() {
        let (folders, files) = fake_folders(&[(r"C:\tools", &["omp.com"])]);
        let exists = |candidate: &Path| files.contains(candidate);
        assert_eq!(
            resolve_command("omp", &folders, None, &exists),
            Some(PathBuf::from(r"C:\tools\omp.com"))
        );
        assert_eq!(
            resolve_command("omp", &folders, Some("   "), &exists),
            Some(PathBuf::from(r"C:\tools\omp.com"))
        );
    }

    #[test]
    fn the_resolver_ignores_association_driven_pathext_entries() {
        let (folders, files) = fake_folders(&[(r"C:\tools", &["codex.js", "codex.cmd"])]);
        let exists = |candidate: &Path| files.contains(candidate);
        assert_eq!(
            resolve_command("codex", &folders, Some(".JS;.CMD"), &exists),
            Some(PathBuf::from(r"C:\tools\codex.cmd"))
        );
        assert_eq!(
            resolve_command("codex", &folders, Some(".JS;.PY"), &exists),
            None,
            "a file association must never become the launch mechanism"
        );
    }

    #[test]
    fn the_resolver_refuses_anything_that_is_not_a_bare_command_name() {
        let (folders, files) = fake_folders(&[(r"C:\tools", &["codex.cmd"])]);
        let exists = |candidate: &Path| files.contains(candidate);
        for name in [
            "",
            ".",
            "..",
            "codex & calc",
            "codex;del",
            "codex|more",
            r"..\codex",
            r"C:\evil\codex",
            "\"codex\"",
            "codex\npause",
        ] {
            assert_eq!(
                resolve_command(name, &folders, None, &exists),
                None,
                "{name:?} must never be treated as a command name"
            );
            assert!(!safe_command_name(name), "{name:?} must not pass as a name");
        }
        for name in [
            "codex",
            "claude",
            "omp",
            "opencode",
            "gemini",
            "cursor-agent",
            "a.b_c",
        ] {
            assert!(safe_command_name(name), "{name:?} is a plain command name");
        }
    }

    #[test]
    fn every_offered_tool_is_a_plain_command_name_with_a_label() {
        for (id, label) in CLI_TOOLS {
            assert!(safe_command_name(id), "{id:?} is not a plain command name");
            assert!(!label.is_empty(), "{id:?} has no label");
            assert_eq!(tool(id), Some((id, label)));
        }
        let ids: Vec<&str> = CLI_TOOLS.iter().map(|(id, _)| *id).collect();
        for wanted in ["codex", "claude", "opencode", "omp", "qwen", "kimi"] {
            assert!(ids.contains(&wanted), "{wanted} must be offered");
        }
        // Names too generic to be safe as a bare command, and tools that only work in WSL.
        for unwanted in ["agent", "cn", "i", "q", "plandex", "kiro-cli", "openhands"] {
            assert!(!ids.contains(&unwanted), "{unwanted} must never be offered");
        }
        // Switched off with their AI entries on 27 Nov 2026 (RETIRED_APPS).
        for removed in [
            "gemini",
            "cline",
            "cursor-agent",
            "copilot",
            "grok",
            "droid",
            "junie",
            "traecli",
            "jules",
            "auggie",
            "crush",
            "amp",
            "goose",
            "aider",
            "interpreter",
            "sgpt",
            "gptme",
        ] {
            assert!(!ids.contains(&removed), "{removed} is no longer offered");
        }
        assert_eq!(
            ids,
            ["codex", "claude", "opencode", "omp", "qwen", "kimi"],
            "exactly these, in the order offered to someone who never chose a tool"
        );
    }

    #[test]
    fn a_name_more_than_one_program_answers_to_says_so() {
        let (folders, files) =
            fake_folders(&[(r"C:\native", &["goose.exe"]), (r"C:\npm", &["goose.cmd"])]);
        let exists = |candidate: &Path| files.contains(candidate);
        let found = resolve_commands("goose", &folders, Some(".EXE;.CMD"), &exists);
        assert_eq!(found.len(), 2, "both programs are seen");
        assert_eq!(
            resolve_command("goose", &folders, Some(".EXE;.CMD"), &exists),
            Some(PathBuf::from(r"C:\native\goose.exe")),
            "the first match is what a command prompt would start"
        );
    }

    #[test]
    fn the_shared_labels_are_the_ones_the_app_already_uses() {
        // Where the rest of Code Hangar already names a tool, the shortcut does not rename it.
        // `codex` and `claude` are the deliberate exceptions:
        // this shortcut starts the CLI, so those two say CLI.
        // Gemini CLI is no longer an AI app Code Hangar lists (switched off on 27 Nov 2026,
        // hangar_discovery::RETIRED_APPS), and this shortcut no longer offers it either.
        let installed = hangar_discovery::detect_installed_apps();
        assert!(installed.iter().all(|app| app.id != "gemini"));
        for id in ["opencode", "omp"] {
            let known = installed
                .iter()
                .find(|app| app.id == id)
                .unwrap_or_else(|| panic!("{id:?} is not one of the apps Code Hangar knows"));
            assert_eq!(
                known.label,
                label_for(id),
                "the shortcut and the rest of the app must name {id:?} the same way"
            );
        }
        for (id, label) in [("codex", "Codex CLI"), ("claude", "Claude Code CLI")] {
            assert_eq!(label_for(id), label, "{id} must say it is the CLI");
            assert!(
                label_for(id).ends_with("CLI"),
                "{id} must tell the person a command-line tool is what opens"
            );
        }
    }

    #[test]
    fn a_project_keeps_its_own_tools_in_its_own_order() {
        let state = AppState::memory().unwrap();
        assert_eq!(cli_shortcut_state(&state, 1).unwrap().chosen.len(), 0);
        let added = cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        assert_eq!(added.primary_id.as_deref(), Some("claude"));
        let added = cli_tool_add(&state, 1, "opencode".to_string()).unwrap();
        assert_eq!(
            added
                .chosen
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["claude", "opencode"]
        );
        // Another project is not affected.
        assert_eq!(cli_shortcut_state(&state, 2).unwrap().chosen.len(), 0);
    }

    #[test]
    fn adding_the_same_tool_twice_changes_nothing() {
        let state = AppState::memory().unwrap();
        cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        let twice = cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        assert_eq!(twice.chosen.len(), 1);
    }

    #[test]
    fn a_typed_name_is_kept_as_the_person_typed_it() {
        let state = AppState::memory().unwrap();
        let added = cli_tool_add(&state, 1, "my-tool".to_string()).unwrap();
        let option = added.chosen.first().expect("the tool was added");
        assert_eq!(option.id, "my-tool");
        assert_eq!(option.label, "my-tool");
        assert!(option.custom, "a typed name is marked as the person's own");
    }

    #[test]
    fn a_name_that_is_not_a_bare_command_is_refused() {
        let state = AppState::memory().unwrap();
        for bad in [
            "C:\\tools\\thing.exe",
            "codex --flag",
            "codex & calc",
            "",
            "  ",
        ] {
            let refused = cli_tool_add(&state, 1, bad.to_string()).unwrap_err();
            assert!(refused.contains("Nothing was added"), "{bad:?}: {refused}");
        }
        assert_eq!(cli_shortcut_state(&state, 1).unwrap().chosen.len(), 0);
    }

    #[test]
    fn removing_a_tool_leaves_the_others_and_uninstalls_nothing() {
        let state = AppState::memory().unwrap();
        cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        cli_tool_add(&state, 1, "codex".to_string()).unwrap();
        let left = cli_tool_remove(&state, 1, "claude".to_string()).unwrap();
        assert_eq!(
            left.chosen
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["codex"]
        );
        let none = cli_tool_remove(&state, 1, "codex".to_string()).unwrap();
        assert!(none.chosen.is_empty());
        assert_eq!(none.primary_id, None);
    }

    #[test]
    fn the_last_used_tool_is_offered_first() {
        let state = AppState::memory().unwrap();
        cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        cli_tool_add(&state, 1, "codex".to_string()).unwrap();
        state
            .db()
            .unwrap()
            .project_cli_tool_mark_used(1, "codex")
            .unwrap();
        let after = cli_shortcut_state(&state, 1).unwrap();
        assert_eq!(after.primary_id.as_deref(), Some("codex"));
        assert_eq!(
            after
                .chosen
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["codex", "claude"]
        );
    }

    #[test]
    fn a_tool_chosen_before_this_version_is_kept() {
        let state = AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .set_cli_shortcut(Some("claude"))
            .unwrap();
        let after = cli_shortcut_state(&state, 1).unwrap();
        assert_eq!(after.primary_id.as_deref(), Some("claude"));
        assert!(after.chosen.iter().any(|option| option.id == "claude"));
    }

    #[test]
    fn a_tool_carried_over_from_the_old_version_can_be_taken_off() {
        // The old choice lives in one global setting, not in the project's own list. Taking it
        // off must clear that too, or the fallback would put it straight back.
        let state = AppState::memory().unwrap();
        state.db().unwrap().set_cli_shortcut(Some("codex")).unwrap();
        assert_eq!(
            cli_shortcut_state(&state, 1).unwrap().primary_id.as_deref(),
            Some("codex")
        );
        let after = cli_tool_remove(&state, 1, "codex".to_string()).unwrap();
        assert!(after.chosen.is_empty(), "{:?}", after.chosen);
        assert_eq!(after.primary_id, None);
        // And it stays off on the next read.
        assert!(cli_shortcut_state(&state, 1).unwrap().chosen.is_empty());
    }

    #[test]
    fn adding_a_second_tool_keeps_the_one_carried_over() {
        let state = AppState::memory().unwrap();
        state.db().unwrap().set_cli_shortcut(Some("codex")).unwrap();
        let after = cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        assert_eq!(
            after
                .chosen
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["codex", "claude"],
            "the tool the project already had is not dropped"
        );
    }

    #[test]
    fn a_name_that_differs_only_by_case_is_the_same_tool() {
        let state = AppState::memory().unwrap();
        // A known tool under another spelling is stored under the name the app uses.
        let after = cli_tool_add(&state, 1, "Claude".to_string()).unwrap();
        assert_eq!(after.chosen.len(), 1);
        assert_eq!(after.chosen[0].id, "claude");
        assert!(!after.chosen[0].custom, "it is a tool the app knows");
        // And the same spelling twice changes nothing.
        let twice = cli_tool_add(&state, 1, "CLAUDE".to_string()).unwrap();
        assert_eq!(twice.chosen.len(), 1);
        // A typed name the project already has is not added twice either.
        let typed = cli_tool_add(&state, 1, "my-tool".to_string()).unwrap();
        assert_eq!(typed.chosen.len(), 2);
        let again = cli_tool_add(&state, 1, "My-Tool".to_string()).unwrap();
        assert_eq!(again.chosen.len(), 2);
    }

    /// A project saved by an older version with a tool that is no longer named here
    /// (27 Nov 2026) keeps it, as a name the person typed, and can still open it.
    #[test]
    fn a_saved_tool_that_is_no_longer_named_stays_as_a_typed_name() {
        let state = AppState::memory().unwrap();
        for (index, removed) in ["aider", "goose", "cursor-agent", "copilot", "gemini"]
            .into_iter()
            .enumerate()
        {
            let project = index as i64 + 1;
            let after = cli_tool_add(&state, project, removed.to_string()).unwrap();
            assert_eq!(after.chosen.len(), 1, "{removed}");
            assert_eq!(after.chosen[0].id, removed);
            assert!(after.chosen[0].custom, "{removed} is now a typed name");
            assert!(after
                .options
                .iter()
                .any(|option| option.id == removed && option.custom && option.chosen));
            assert_eq!(
                chosen_tool_for_launch(&state, project, Some(removed.to_string())).unwrap(),
                removed
            );
        }
    }

    #[test]
    fn a_launch_request_must_name_a_tool_chosen_for_that_project() {
        let state = AppState::memory().unwrap();
        cli_tool_add(&state, 1, "claude".to_string()).unwrap();
        cli_tool_add(&state, 1, "my-tool".to_string()).unwrap();
        cli_tool_add(&state, 2, "codex".to_string()).unwrap();

        assert_eq!(chosen_tool_for_launch(&state, 1, None).unwrap(), "claude");
        assert_eq!(
            chosen_tool_for_launch(&state, 1, Some("MY-TOOL".to_string())).unwrap(),
            "my-tool",
            "a chosen custom command keeps its saved spelling"
        );
        assert_eq!(
            chosen_tool_for_launch(&state, 1, Some("CLAUDE".to_string())).unwrap(),
            "claude"
        );
        for unchosen in ["powershell", "codex"] {
            let refused =
                chosen_tool_for_launch(&state, 1, Some(unchosen.to_string())).unwrap_err();
            assert!(refused.contains("Choose that tool"), "{refused}");
            assert!(refused.ends_with("Nothing was opened."), "{refused}");
        }
        assert_eq!(chosen_tool_for_launch(&state, 2, None).unwrap(), "codex");
    }

    #[test]
    fn the_open_api_refuses_an_unchosen_tool_before_any_native_launch() {
        let folder = tempfile::tempdir().unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, folder.path().to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "claude".to_string()).unwrap();
        let refused = open_project_cli_session(&state, project_id, Some("powershell".to_string()))
            .unwrap_err();
        assert!(refused.contains("Choose that tool"), "{refused}");
        assert!(refused.ends_with("Nothing was opened."), "{refused}");
    }

    #[test]
    fn a_legacy_choice_still_opens_without_an_explicit_tool_id() {
        let state = AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .set_cli_shortcut(Some("claude"))
            .unwrap();
        assert_eq!(chosen_tool_for_launch(&state, 1, None).unwrap(), "claude");
        assert_eq!(
            chosen_tool_for_launch(&state, 1, Some("CLAUDE".to_string())).unwrap(),
            "claude"
        );
    }

    #[test]
    fn what_a_command_prompt_would_start_comes_from_the_path_only() {
        // A tool found only in a package manager's folder is recognised, but nothing claims a
        // command prompt would start it: `cmd` searches PATH, and that is what the person sees.
        let (folders, files) = fake_folders(&[(r"C:\npm-global", &["mytool.cmd"])]);
        let exists = |candidate: &Path| files.contains(candidate);
        assert_eq!(
            resolve_commands("mytool", &folders, None, &exists).len(),
            1,
            "the wider search still finds it"
        );
        assert!(
            resolve_commands("mytool", &[], None, &exists).is_empty(),
            "but nothing on PATH means nothing to name as the one a command prompt would start"
        );
    }

    #[test]
    fn every_refusal_says_nothing_happened_at_the_end() {
        let state = AppState::memory().unwrap();
        let mut refusals = vec![
            open_project_cli_session(&state, 4_242, None).unwrap_err(),
            cli_tool_add(&state, 1, "not a name".to_string()).unwrap_err(),
            cli_tool_add(&state, 1, "codex --flag".to_string()).unwrap_err(),
            cli_folder(r"\\server\share\project").unwrap_err(),
        ];
        let missing = std::env::temp_dir().join("code-hangar-cli-refusal-check");
        refusals.push(cli_folder(&missing.to_string_lossy()).unwrap_err());
        for refusal in refusals {
            assert!(
                refusal.ends_with("Nothing was opened.") || refusal.ends_with("Nothing was added."),
                "{refusal}"
            );
        }
    }

    #[test]
    fn opening_without_a_tool_is_refused_in_plain_words() {
        let state = AppState::memory().unwrap();
        let refused = open_project_cli_session(&state, 4_242, None).unwrap_err();
        assert_eq!(
            refused,
            "That project is no longer in Code Hangar. Nothing was opened."
        );
    }

    #[test]
    fn the_options_say_which_tools_this_pc_has() {
        let state = AppState::memory().unwrap();
        let options = cli_shortcut_state(&state, 1).unwrap().options;
        // The app's own list is always offered, found or not, so nothing is hidden.
        for (id, label) in CLI_TOOLS {
            let option = options
                .iter()
                .find(|option| option.id == id)
                .expect("offered");
            assert_eq!(option.label, label);
            assert!(!option.custom);
            if option.found {
                assert!(option.path.is_some(), "{id} found but with no path");
            }
        }
    }

    #[test]
    fn a_folder_that_is_not_there_is_refused_in_plain_words() {
        let missing = std::env::temp_dir().join("code-hangar-cli-folder-that-is-not-there");
        let refused = cli_folder(&missing.to_string_lossy()).unwrap_err();
        assert!(refused.contains("isn't there any more"), "{refused}");
        assert!(refused.contains("Nothing was opened."), "{refused}");
    }

    #[test]
    fn a_network_folder_is_refused_because_a_console_cannot_start_there() {
        for path in [r"\\server\share\project", "//server/share/project"] {
            let refused = cli_folder(path).unwrap_err();
            assert!(refused.contains("not on a network path"), "{refused}");
            assert!(refused.contains("Nothing was opened."), "{refused}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_launch_binds_the_exact_batch_wrapper_inside_the_project_folder() {
        let folder = PathBuf::from(r"C:\CH-accept\linkhold3");
        let program = PathBuf::from(r"C:\Program Files\AI Tools\claude.cmd");
        let line = cli_command(&folder, &program).unwrap();
        assert_eq!(
            line.get_program(),
            crate::windows_system_binary("cmd.exe").unwrap().as_os_str(),
            "the shell itself comes from Windows' checked system directory"
        );
        assert_eq!(
            line.get_args()
                .map(|arg| arg.to_string_lossy().to_string())
                .collect::<Vec<_>>(),
            vec![
                "/D".to_string(),
                "/V:OFF".to_string(),
                "/S".to_string(),
                "/K".to_string(),
                format!("\"\"{}\"\"", program.display()),
            ],
            "cmd receives the exact absolute wrapper rather than a name to resolve"
        );
        assert_eq!(line.get_current_dir(), Some(folder.as_path()));
        assert!(
            line.get_envs().any(|(name, value)| name.to_string_lossy()
                == "NoDefaultCurrentDirectoryInExePath"
                && value == Some(std::ffi::OsStr::new("1"))),
            "a program sitting in the project folder must not shadow the installed tool"
        );
    }

    #[cfg(windows)]
    #[test]
    fn quoted_exact_batch_path_executes_as_one_command_even_with_shell_metacharacters() {
        use std::os::windows::process::CommandExt;

        let root = tempfile::tempdir().unwrap();
        let tools = root.path().join("AI tools & shims");
        std::fs::create_dir(&tools).unwrap();
        let program = tools.join("exact tool.cmd");
        let marker = tools.join("exact-marker.txt");
        std::fs::write(
            &program,
            b"@echo off\r\n>\"%~dp0exact-marker.txt\" echo exact\r\n",
        )
        .unwrap();
        let (pinned, _, _) = pin_cli_object(&program, false).unwrap();
        let mut command = Command::new(crate::windows_system_binary("cmd.exe").unwrap());
        command.args(["/D", "/V:OFF", "/S", "/C"]);
        command.raw_arg(batch_program_command_arg(&program).unwrap());
        let status = command.status().unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(marker).unwrap().trim(), "exact");
        drop(pinned);
    }

    #[cfg(windows)]
    #[test]
    fn native_executables_are_launched_directly_by_absolute_path() {
        let folder = PathBuf::from(r"C:\CH-accept\linkhold3");
        let program = crate::windows_system_binary("cmd.exe").unwrap();
        let line = cli_command(&folder, &program).unwrap();
        assert_eq!(line.get_program(), program.as_os_str());
        assert_eq!(line.get_args().count(), 0);
        assert_eq!(line.get_current_dir(), Some(folder.as_path()));
    }

    #[cfg(windows)]
    #[test]
    fn a_pinned_native_executable_remains_launchable_by_exact_path() {
        let program = crate::windows_system_binary("cmd.exe").unwrap();
        let (pinned, _, _) = pin_cli_object(&program, false).unwrap();
        let status = Command::new(&program)
            .args(["/D", "/C", "exit", "/B", "0"])
            .status()
            .unwrap();
        assert!(status.success());
        drop(pinned);
    }

    #[cfg(windows)]
    #[test]
    fn the_exact_program_handle_blocks_edit_and_replacement_until_launch_finishes() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("tool.cmd");
        std::fs::write(&program, b"@echo off\r\n").unwrap();
        let (handle, _, _) = pin_cli_object(&program, false).unwrap();
        assert!(std::fs::write(&program, b"changed\r\n").is_err());
        assert!(std::fs::remove_file(&program).is_err());
        drop(handle);
        std::fs::write(&program, b"changed\r\n").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn native_confirmation_text_cannot_hide_a_path_line_or_reverse_its_direction() {
        let safe = dialog_safe_path(Path::new(
            "C:\\project\nother\u{061C}\u{202E}\u{206A}folder",
        ));
        assert!(safe.contains("\\u{A}"), "{safe}");
        assert!(safe.contains("\\u{61C}"), "{safe}");
        assert!(safe.contains("\\u{202E}"), "{safe}");
        assert!(safe.contains("\\u{206A}"), "{safe}");
        assert!(!safe.contains('\n'));
        assert!(!safe.contains('\u{061C}'));
        assert!(!safe.contains('\u{202E}'));
        assert!(!safe.contains('\u{206A}'));
    }

    #[cfg(windows)]
    #[test]
    fn windows_asks_the_first_time_and_again_only_when_the_program_changes() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, project.to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "cmd".to_string()).unwrap();
        let target = checked_cli_launch_target(&state, project_id, Some("cmd".to_string()))
            .unwrap()
            .target;

        // First time: Windows asks; a Yes gives the key to remember.
        let mut asked = 0;
        let key = confirm_unless_already_approved(&state, project_id, &target, |_| {
            asked += 1;
            Ok(true)
        })
        .unwrap()
        .expect("a first Yes is remembered");
        assert_eq!(asked, 1);
        state
            .db()
            .unwrap()
            .project_cli_tool_set_approved_program(project_id, "cmd", &key)
            .unwrap();

        // Same program: no question.
        let again = confirm_unless_already_approved(&state, project_id, &target, |_| {
            panic!("an approved program must not ask again")
        })
        .unwrap();
        assert!(again.is_none());

        // A No is still a refusal, and nothing new is remembered.
        state
            .db()
            .unwrap()
            .project_cli_tool_set_approved_program(project_id, "cmd", "program:other")
            .unwrap();
        let refused = confirm_unless_already_approved(&state, project_id, &target, |_| Ok(false))
            .unwrap_err();
        assert!(refused.ends_with("Nothing was opened."), "{refused}");
    }

    #[cfg(windows)]
    #[test]
    fn an_updated_program_asks_again_unless_that_is_turned_off() {
        let base = tempfile::tempdir().unwrap();
        let program = base.path().join("tool.exe");
        std::fs::write(&program, b"version 1").unwrap();
        let identity = hangar_fs::inspect_path_identity(&program);
        let target = CliLaunchTarget {
            id: "tool".to_string(),
            label: "Tool".to_string(),
            folder: base.path().to_path_buf(),
            folder_volume_id: "1".to_string(),
            folder_inode_key: "1".to_string(),
            program: program.clone(),
            program_volume_id: identity.volume_id.clone().unwrap_or_default(),
            program_inode_key: identity.inode_key.clone().unwrap_or_default(),
        };
        let watching = approved_program_key(&target, true);
        let path_only = approved_program_key(&target, false);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&program, b"version 2, a bigger update").unwrap();
        assert_ne!(
            approved_program_key(&target, true),
            watching,
            "an update asks again"
        );
        assert_eq!(
            approved_program_key(&target, false),
            path_only,
            "turned off, it doesn't"
        );
    }

    #[cfg(windows)]
    #[test]
    fn declining_native_confirmation_never_opens_or_marks_a_tool_used() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, project.to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "cmd".to_string()).unwrap();
        let mut asked = false;
        let refused = open_project_cli_session_with_confirmation(
            &state,
            project_id,
            Some("CMD".to_string()),
            |target| {
                asked = true;
                assert_eq!(target.id, "cmd");
                assert_eq!(target.folder, project);
                assert_eq!(target.program.file_name(), Some(OsStr::new("cmd.exe")));
                Ok(false)
            },
        )
        .unwrap_err();
        assert!(asked);
        assert!(refused.contains("cancelled"), "{refused}");
        assert!(refused.ends_with("Nothing was opened."), "{refused}");
        assert_eq!(
            state
                .db()
                .unwrap()
                .project_cli_tool_last_used(project_id)
                .unwrap(),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_project_folder_is_pinned_while_confirmation_is_open() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, project.to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "cmd".to_string()).unwrap();
        let refused = open_project_cli_session_with_confirmation(
            &state,
            project_id,
            Some("cmd".to_string()),
            |_| {
                assert!(std::fs::remove_dir(&project).is_err());
                Ok(false)
            },
        )
        .unwrap_err();
        assert!(refused.contains("cancelled"), "{refused}");
        assert_eq!(
            state
                .db()
                .unwrap()
                .project_cli_tool_last_used(project_id)
                .unwrap(),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_project_folder_cannot_be_replaced_during_confirmation() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        let replacement = base.path().join("replacement");
        let old = base.path().join("old-project");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&replacement).unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, project.to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "cmd".to_string()).unwrap();
        let refused = open_project_cli_session_with_confirmation(
            &state,
            project_id,
            Some("cmd".to_string()),
            |_| {
                assert!(std::fs::rename(&project, &old).is_err());
                Ok(false)
            },
        )
        .unwrap_err();
        assert!(refused.contains("cancelled"), "{refused}");
        assert_eq!(
            state
                .db()
                .unwrap()
                .project_cli_tool_last_used(project_id)
                .unwrap(),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_tool_removed_during_confirmation_is_refused_before_spawn() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let state = AppState::memory().unwrap();
        let root = crate::roots_add(&state, project.to_string_lossy().into_owned()).unwrap();
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        cli_tool_add(&state, project_id, "cmd".to_string()).unwrap();
        let refused = open_project_cli_session_with_confirmation(
            &state,
            project_id,
            Some("cmd".to_string()),
            |_| {
                cli_tool_remove(&state, project_id, "cmd".to_string()).unwrap();
                Ok(true)
            },
        )
        .unwrap_err();
        assert!(refused.ends_with("Nothing was opened."), "{refused}");
        assert_eq!(
            state
                .db()
                .unwrap()
                .project_cli_tool_last_used(project_id)
                .unwrap(),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn discovery_and_launch_ignore_unsafe_path_entries() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        let project_bin = project.join("bin");
        let installed = base.path().join("installed-tools");
        std::fs::create_dir_all(&project_bin).unwrap();
        std::fs::create_dir_all(&installed).unwrap();
        let identity = hangar_fs::inspect_path_identity(&project);
        if identity.volume_id.is_some() && identity.inode_key.is_some() {
            assert!(path_has_project_ancestor_by_identity(
                &project_bin,
                &project
            ));
            assert!(!path_has_project_ancestor_by_identity(&installed, &project));
        }
        let path = std::env::join_paths([
            installed.clone(),
            project.clone(),
            project_bin.clone(),
            PathBuf::from("."),
            PathBuf::from(r".\bin"),
            PathBuf::from(r"C:relative"),
            PathBuf::from(r"\\server\share\bin"),
        ])
        .unwrap();
        let safe = safe_path_entries(&path, Some(&project));
        let cleaned = child_path(Some(&path), &project);
        assert_eq!(
            std::env::split_paths(&cleaned).collect::<Vec<_>>(),
            safe,
            "the child sees exactly the directories discovery searched"
        );
        assert_eq!(safe, vec![installed.clone()]);

        let folders = safe
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let files = [installed.join("codex.cmd"), project_bin.join("claude.cmd")]
            .into_iter()
            .collect::<HashSet<_>>();
        let exists = |candidate: &Path| files.contains(candidate);
        assert_eq!(
            resolve_command("codex", &folders, None, &exists),
            Some(installed.join("codex.cmd"))
        );
        assert_eq!(resolve_command("claude", &folders, None, &exists), None);
    }

    #[test]
    fn the_launch_never_captures_hides_or_stops_the_tool() {
        let source = include_str!("cli_shortcut.rs");
        let body = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .expect("the module body is everything before its own tests");
        for (needle, why) in [
            ("Stdio::piped", "no output is captured"),
            (".output(", "no output is captured"),
            (".wait_with_output", "nothing waits for the tool"),
            ("CREATE_NO_WINDOW", "the window must stay visible"),
            ("CREATE_SUSPENDED", "this is not a controlled check"),
            ("kill(", "Code Hangar never stops the tool"),
            (r#""/C""#, "the shell keeps the window open"),
            (r#""/c""#, "the shell keeps the window open"),
            (r#""start""#, "never route through the shell's own launcher"),
        ] {
            assert!(
                !body.contains(needle),
                "cli_shortcut.rs must not contain {needle}: {why}"
            );
        }
        assert!(
            body.contains("CREATE_NEW_CONSOLE"),
            "the whole point of this module is the console window of its own"
        );
        assert!(
            body.contains("code-hangar-cli-lease") && body.contains("child.wait()"),
            "a background guardian must retain the pinned paths until the visible console closes"
        );
    }
}
