//! Windows questions outside the webview for destructive actions and connector
//! authority changes. Facts come from hangar-api, never from text supplied by the page.

#[cfg(feature = "mutation")]
use hangar_api::{BackupDeleteFacts, FinalRemoveNativeFacts};

#[cfg(windows)]
#[cfg(feature = "mutation")]
const BACKUP_CHANGED: &str = "Recovery changed since you opened this, so nothing was deleted. Review the updated facts and confirm again.";

/// Delete backup says in plain sight that it can't be undone.
#[cfg(feature = "mutation")]
const BACKUP_DELETE_PERMANENT: &str =
    " This permanently deletes these backup copies. Code Hangar can't get them back.";

#[cfg(feature = "mutation")]
pub fn check_backup_request(
    facts: &BackupDeleteFacts,
    backup_id: i64,
    digest: &str,
    acknowledged_only_copy_files: u64,
) -> Result<(), String> {
    if facts.backup_id != backup_id
        || facts.digest != digest
        || facts.blocker.is_some()
        || facts.only_copy_files != acknowledged_only_copy_files
    {
        return Err(BACKUP_CHANGED.to_string());
    }
    Ok(())
}

/// "Forget this backup": only for the facts shown, only while Forget is
/// offered, and with the "I understand" tick for exactly the only-copy count shown.
#[cfg(feature = "mutation")]
pub fn check_forget_request(
    facts: &BackupDeleteFacts,
    backup_id: i64,
    digest: &str,
    acknowledged_only_copy_files: u64,
) -> Result<(), String> {
    if facts.backup_id != backup_id
        || !facts.can_forget
        || facts.digest != digest
        || facts.only_copy_files != acknowledged_only_copy_files
    {
        return Err("This backup changed since you opened it, or its list of files is back. Nothing changed. Open Delete backup again.".to_string());
    }
    Ok(())
}

/// Keep line breaks and direction controls in names from changing the meaning
/// or layout of a native Yes/No question.
pub(crate) fn dialog_safe_text(value: &str) -> String {
    hangar_core::question_text::question_safe_text(value)
}

/// "1 file" / "3 files": a count with the word that fits it.
fn count_text(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// A moment the way the app lists it: in this PC's time zone, "2026-09-04 13:00".
fn local_moment_text<Tz: chrono::TimeZone>(
    moment: chrono::DateTime<chrono::Utc>,
    zone: &Tz,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    moment
        .with_timezone(zone)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// A saved time ("2026-09-04T10:00:00+00:00") the way people read it, in this PC's time
/// zone as the app lists it ("2026-09-04 13:00" in UTC+3).
fn when_text(stamp: &str) -> String {
    when_text_in(stamp, &chrono::Local)
}

/// [`when_text`] in `zone`. A time without a recognisable zone keeps its own
/// digits; anything that doesn't look like a time is shown as it is, made safe
/// for the dialog.
fn when_text_in<Tz: chrono::TimeZone>(stamp: &str, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if let Ok(moment) = chrono::DateTime::parse_from_rfc3339(stamp) {
        return local_moment_text(moment.with_timezone(&chrono::Utc), zone);
    }
    let looks_like_time = stamp.len() >= 16
        && stamp.is_char_boundary(10)
        && stamp.is_char_boundary(11)
        && stamp.is_char_boundary(16)
        && stamp.as_bytes()[10] == b'T';
    if !looks_like_time {
        return dialog_safe_text(stamp);
    }
    let zone = stamp[16..].trim_start_matches(|c: char| c == ':' || c == '.' || c.is_ascii_digit());
    let zone = match zone {
        "Z" | "+00:00" => " UTC".to_string(),
        "" => String::new(),
        other => format!(" (UTC{other})"),
    };
    dialog_safe_text(&format!("{} {}{zone}", &stamp[..10], &stamp[11..16]))
}

/// Seconds since 1970 in this PC's time zone, as the app lists times: "2026-01-02 17:05" in
/// UTC+3.
#[cfg(feature = "mutation")]
fn unix_time_text(seconds: u64) -> String {
    unix_time_text_in(seconds, &chrono::Local)
}

/// [`unix_time_text`] in `zone`; a moment chrono can't place is written in UTC, saying so.
#[cfg(feature = "mutation")]
fn unix_time_text_in<Tz: chrono::TimeZone>(seconds: u64, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0))
        .map(|moment| local_moment_text(moment, zone))
        .unwrap_or_else(|| unix_time_text_utc(seconds))
}

/// Seconds since 1970 as "2026-01-02 14:05 UTC".
#[cfg(feature = "mutation")]
fn unix_time_text_utc(seconds: u64) -> String {
    // Days to a calendar date (Howard Hinnant's civil_from_days), all in UTC.
    let days = (seconds / 86_400) as i64;
    let minutes_of_day = (seconds % 86_400) / 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        minutes_of_day / 60,
        minutes_of_day % 60
    )
}

/// What kind of save a previous version was kept before, in the words of Previous versions
/// (`snapshotOriginLabel` in `PreviousVersions.tsx`).
#[cfg(feature = "mutation")]
fn change_origin_text(origin: &str) -> &'static str {
    match origin {
        "manual" => "a text edit",
        "value" => "a value change",
        "ai_suggestion" => "an AI suggestion",
        "ai_session" => "AI changes",
        "restore" => "a restore",
        _ => "a saved change",
    }
}

/// An AI app's name as Remove from Code Hangar shows it (`REMOVAL_APP_LABELS` in
/// `removeProjectDialog.ts`). A name this build doesn't know is shown as itself.
#[cfg(feature = "mutation")]
fn app_display_name(app: &str) -> String {
    match app {
        "antigravity" => "Antigravity".to_string(),
        "cursor" => "Cursor".to_string(),
        "codex" | "chatgpt" => "ChatGPT / Codex".to_string(),
        "claude" | "claude_code" => "Claude Code".to_string(),
        "hermes" => "Hermes".to_string(),
        "opencode" => "OpenCode".to_string(),
        other => dialog_safe_text(other),
    }
}

/// A size in the units people read: "193 B", "4.2 KB", "1.5 GB".
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(feature = "mutation")]
pub fn backup_confirmation_message(facts: &BackupDeleteFacts) -> String {
    use std::fmt::Write;

    let action = if facts.already_gone {
        "Remove this backup from Recovery?"
    } else {
        "Delete this backup?"
    };
    let mut message = format!(
        "{action}\n\nFolder: {}\nFiles: {}\nSize: {}",
        dialog_safe_text(&facts.folder),
        facts.files,
        size_text(facts.bytes),
    );
    if facts.folder_missing {
        message.push_str("\n\nCode Hangar can't find this folder. If you moved or renamed it, its copies are still there and Code Hangar won't look for them. Deleting removes this backup from Recovery.");
    } else if facts.already_gone {
        message.push_str(
            "\n\nIts folder and its list of files are already gone. Yes removes it from Recovery.",
        );
    } else {
        message.push_str("\n\nCode Hangar deletes only the copies this backup made, as its list of files records them. Anything else in the folder stays, and your project files aren't touched.");
        message.push_str(BACKUP_DELETE_PERMANENT);
    }
    if facts.unfinished {
        message.push_str(
            "\nAn earlier delete of this backup didn't finish. Yes deletes what is left.",
        );
    }
    if facts.only_copy_files > 0 {
        let _ = write!(
            message,
            "\n\n{}\nOriginal folders:",
            hangar_api::backup_loss_warning(facts)
        );
        for group in facts.only_copy.iter().take(5) {
            let _ = write!(
                message,
                "\n- {} ({})",
                dialog_safe_text(&group.folder),
                count_text(group.files, "file", "files"),
            );
            if group.unverified_deleted_versions > 0 {
                let _ = write!(
                    message,
                    " · version unverified for {}",
                    count_text(group.unverified_deleted_versions, "file", "files")
                );
            }
        }
        if facts.only_copy.len() > 5 {
            let _ = write!(
                message,
                "\n- and {} more folders, listed in Code Hangar",
                facts.only_copy.len() - 5
            );
        }
    }
    message.push_str("\n\nChoose Yes only if you just asked for this in Code Hangar. No leaves the backup as it is.");
    message
}

#[cfg(feature = "mutation")]
pub fn permanent_confirmation_message(facts: &FinalRemoveNativeFacts) -> String {
    use std::fmt::Write;

    // Items, not files: the count includes folders, as Recovery counts them.
    let mut message = format!(
        "Delete {} permanently from the recovery folder?\nThey came from {}.\n\nWhere they were (first {} of {}):",
        count_text(facts.target_count as u64, "item", "items"),
        count_text(facts.project_count as u64, "project", "projects"),
        facts.sample_original_paths.len(),
        facts.target_count,
    );
    for path in &facts.sample_original_paths {
        let _ = write!(message, "\n- {}", dialog_safe_text(path));
    }
    message.push_str("\n\nThis can't be undone in Code Hangar. Safety archives and your backup are kept. Only the copies in the recovery folder are deleted: your project files aren't touched.\n\nChoose Yes only if you checked the full list in Code Hangar. No deletes nothing.");
    message
}

/// No grant or delete call may run until the native answer is explicitly Yes.
pub fn run_after_yes<T>(
    confirm: impl FnOnce() -> Result<bool, String>,
    action: impl FnOnce() -> Result<T, String>,
    cancelled_message: &str,
) -> Result<T, String> {
    if !confirm()? {
        return Err(cancelled_message.to_string());
    }
    action()
}

/// The closing line of the person's own questions, which is untrue when an AI app asked.
const JUST_ASKED_IN_CODE_HANGAR: &str =
    "Choose Yes only if you just asked for this in Code Hangar.";

/// A question as the person reads it. When an AI app caused it (`AiCausedQuestions`), it
/// starts with "<app> asked:" and never claims the person asked for it in Code Hangar.
pub(crate) fn question_for_asker(message: &str) -> String {
    if !hangar_core::ai_caused_questions() {
        return message.to_string();
    }
    let app = hangar_core::ai_causing_app()
        .map(|name| name.trim().chars().take(60).collect::<String>())
        .filter(|name| !name.is_empty())
        .map(|name| {
            format!(
                "{} (an AI app connected to Code Hangar)",
                dialog_safe_text(&name)
            )
        })
        .unwrap_or_else(|| "An AI app connected to Code Hangar".to_string());
    let body = message.replace(
        JUST_ASKED_IN_CODE_HANGAR,
        "You didn't ask for this in Code Hangar: an AI app did. Choose Yes only if you want it.",
    );
    format!("{app} asked:\n\n{body}")
}

/// Ask through `show`, guarded (`hangar_core::guarded_yes`) and naming the AI app when one
/// caused the question.
fn ask_yes_no(
    title: &str,
    message: &str,
    mut show: impl FnMut(&str, &str) -> Result<bool, String>,
) -> Result<bool, String> {
    let message = question_for_asker(message);
    hangar_core::guarded_yes(|asked_again| {
        if asked_again {
            show(
                title,
                &format!("{message}\n\n{}", hangar_core::QUICK_YES_AGAIN),
            )
        } else {
            show(title, &message)
        }
    })
}

#[cfg(windows)]
pub(crate) fn windows_yes_no(title: &str, message: &str) -> Result<bool, String> {
    // A page can call IPC repeatedly. Never stack native questions: the slot is shared with the
    // Viewer's own question and with the one the API layer shows when a tool is opened.
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing was changed.".to_string()
    })?;
    // A question an AI app caused (through the desktop's hook for AI apps, or the AI request
    // worker): it names the app, and a quick Yes is asked again.
    ask_yes_no(title, message, message_box_yes_no)
}

/// The same question, or `None` when another Windows question is open right now (the
/// caller tries again later instead of failing). Used by the AI request worker.
#[cfg(all(windows, feature = "agent_automation"))]
pub(crate) fn windows_yes_no_when_free(title: &str, message: &str) -> Result<Option<bool>, String> {
    let Ok(_slot) = hangar_core::NativeQuestionSlot::acquire() else {
        return Ok(None);
    };
    // The worker runs inside `AiCausedQuestions`: a quick Yes is asked again.
    hangar_core::guarded_yes(|asked_again| {
        if asked_again {
            message_box_yes_no(
                title,
                &format!("{message}\n\n{}", hangar_core::QUICK_YES_AGAIN),
            )
        } else {
            message_box_yes_no(title, message)
        }
    })
    .map(Some)
}

/// Whether a Windows question is open right now: the AI request worker doesn't prepare
/// questions it can't show, and a close request tells the window so (every edition). A
/// read only; it never takes the slot.
pub(crate) fn native_question_open() -> bool {
    hangar_core::NativeQuestionSlot::is_open()
}

/// The box itself, owned by the main window and refused in a test run
/// (`hangar_api::native_question`, the one place every Windows question opens).
#[cfg(windows)]
fn message_box_yes_no(title: &str, message: &str) -> Result<bool, String> {
    hangar_api::native_question::ask_yes_no(title, message)?
        .ok_or_else(|| "Windows couldn't show the question. Nothing was changed.".to_string())
}

#[cfg(not(windows))]
pub(crate) fn windows_yes_no(_title: &str, _message: &str) -> Result<bool, String> {
    Err("Native confirmation is available only on Windows. Nothing was changed.".to_string())
}

#[cfg(all(not(windows), feature = "agent_automation"))]
pub(crate) fn windows_yes_no_when_free(
    _title: &str,
    _message: &str,
) -> Result<Option<bool>, String> {
    Err("Native confirmation is available only on Windows. Nothing was changed.".to_string())
}

pub fn confirm_local_path_access(
    facts: &hangar_api::LocalPathAuthorizationFacts,
    action: &str,
) -> Result<bool, String> {
    use std::fmt::Write;

    // What Yes does, in one line, so Yes and No cannot be confused. Browsing is remembered for a
    // short while; every other action is bound to this exact object as it is right now.
    let scope = if facts.kind == "folder" && action.contains("browse") {
        "Yes lets Code Hangar open supported files in this folder while Code Hangar stays open."
    } else {
        "Yes allows only this, on this folder or file as it is now. If it changes, Code Hangar asks again."
    };
    let what = if facts.kind == "folder" {
        "Folder"
    } else {
        "File"
    };
    let mut message = format!(
        "Allow Code Hangar to {action}?\n\n{what}: {}",
        dialog_safe_text(&facts.path),
    );
    // Size describes a file. A folder has no single size, so "Size: folder" would only
    // puzzle the person reading the question.
    if let Some(bytes) = facts.size_bytes {
        let _ = write!(message, "\nSize: {}", size_text(bytes));
    }
    let _ = write!(
        message,
        "\n\n{scope}\n\nChoose Yes only if you just asked for this in Code Hangar. No does nothing."
    );
    windows_yes_no("Code Hangar: allow access?", &message)
}

pub fn wsl_scan_enable_confirmation_message(facts: &hangar_api::WslScanNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = String::from(
        "Let Code Hangar also look inside WSL (Linux on Windows) for your AI tools and conversations?",
    );
    if facts.distro_names.is_empty() {
        message.push_str("\n\nNo Linux system is set up in WSL right now. This setting also covers ones you add later.");
    } else {
        let _ = write!(
            message,
            "\n\nLinux systems in WSL (first {} of {}):",
            facts.distro_names.len().min(20),
            facts.distro_names.len()
        );
        for distro in facts.distro_names.iter().take(20) {
            let _ = write!(message, "\n- {}", dialog_safe_text(distro));
        }
    }
    message.push_str("\n\nWhen Code Hangar looks for projects, it then opens the WSL folders on this PC (\\\\wsl.localhost) and reads the project lists and conversations your AI tools keep there. This can start a Linux system that is stopped. Nothing is sent anywhere.\n\nThe setting stays on until you turn it off. Yes turns it on. No keeps WSL off.");
    message
}

pub fn confirm_wsl_scan_enable(facts: &hangar_api::WslScanNativeFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: also look inside WSL?",
        &wsl_scan_enable_confirmation_message(facts),
    )
}

pub fn project_review_confirmation_message(facts: &hangar_api::ProjectReviewNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Mark {} as reviewed?\n\nFolder: {}\nReviewed up to: {}\nAI conversations: {} ({} with a date, {} without one)\nGit: {}",
        dialog_safe_text(&facts.project_name),
        dialog_safe_text(&facts.project_path),
        when_text(&facts.session_cutoff_utc),
        facts.session_count,
        facts.dated_session_count,
        facts.undated_session_count,
        if facts.git_head.is_some() {
            "its current state is included"
        } else if std::path::Path::new(&facts.project_path)
            .join(".git")
            .symlink_metadata()
            .is_ok()
        {
            // The project uses Git, but this PC has no Git program to read it.
            "not read (Git isn't installed on this PC)"
        } else {
            "no Git history found"
        },
    );
    if facts.future_dated_session_count > 0 {
        let _ = write!(
            message,
            "\n\n{} dated in the future {} covered. They keep showing as new.",
            count_text(
                facts.future_dated_session_count,
                "conversation",
                "conversations"
            ),
            if facts.future_dated_session_count == 1 {
                "isn't"
            } else {
                "aren't"
            },
        );
    }
    if !facts.inventory_complete {
        message.push_str("\n\nThe list of AI conversations may be incomplete, so newer work could be missing from it.");
    }
    message.push_str("\n\nNext time, Code Hangar shows only AI work newer than this. Marking changes no files and makes no commit. Code Hangar checks everything again after Yes; if anything changed, it saves nothing.\n\nChoose Yes only if you just asked for this in Code Hangar. No saves nothing.");
    message
}

pub fn confirm_project_review(
    facts: &hangar_api::ProjectReviewNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: mark as reviewed?",
        &project_review_confirmation_message(facts),
    )
}

/// Used by the Viewer (standalone document) commands, which exist only where file changes do.
#[cfg(feature = "mutation")]
pub fn confirm_exact_local_file_change(
    action: &str,
    path: &hangar_api::LocalPathAuthorizationFacts,
    before_hash: &str,
    after_hash: &str,
    added_lines: u64,
    removed_lines: u64,
) -> Result<bool, String> {
    // The hashes stay bound by the caller; the person reads the file and the size of the change.
    let _ = (before_hash, after_hash);
    windows_yes_no(
        "Code Hangar: change this file?",
        &format!(
            "{action}?\n\nFile: {}\nLines added: {}\nLines removed: {}\n\nCode Hangar keeps the text from before as an old copy, so you can go back. It checks the file again after Yes; if it changed, nothing is saved.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.",
            dialog_safe_text(&path.path),
            added_lines,
            removed_lines,
        ),
    )
}

pub fn confirm_protected_file_reveal(
    facts: &hangar_api::FileRevealNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: show this file's contents?",
        &protected_file_reveal_message(facts),
    )
}

pub fn protected_file_reveal_message(facts: &hangar_api::FileRevealNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Show the contents of this {} file?\n\nFile: {}",
        if facts.allow_sensitive_reveal {
            "private"
        } else {
            "protected"
        },
        dialog_safe_text(&facts.path.path),
    );
    if let Some(bytes) = facts.path.size_bytes {
        let _ = write!(message, "\nSize: {}", size_text(bytes));
    }
    if facts.allow_sensitive_reveal {
        message.push_str("\n\nIt looks like it holds passwords or keys.");
    }
    message.push_str("\n\nCode Hangar shows its text on this screen only and saves nothing.\n\nChoose Yes only if you just asked for this in Code Hangar. No shows nothing.");
    message
}

pub fn confirm_session_content_reveal(
    facts: &hangar_api::LocalPathAuthorizationFacts,
    content_blake3: &str,
    reveal: bool,
    max_bytes: Option<u64>,
    load_full: bool,
) -> Result<bool, String> {
    // The content hash stays bound by the caller; the person reads what will be shown.
    let _ = content_blake3;
    windows_yes_no(
        "Code Hangar: show this AI conversation?",
        &session_content_reveal_message(facts, reveal, max_bytes, load_full),
    )
}

pub fn session_content_reveal_message(
    facts: &hangar_api::LocalPathAuthorizationFacts,
    reveal: bool,
    max_bytes: Option<u64>,
    load_full: bool,
) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Show this AI conversation?\n\nFile: {}",
        dialog_safe_text(&facts.path)
    );
    if let Some(bytes) = facts.size_bytes {
        let _ = write!(message, "\nSize: {}", size_text(bytes));
    }
    let shows = if load_full {
        "the whole conversation".to_string()
    } else {
        max_bytes.map_or_else(
            || "the first part".to_string(),
            |bytes| format!("the first {}", size_text(bytes)),
        )
    };
    let _ = write!(message, "\nShows: {shows}");
    message.push_str(if reveal {
        "\nSecrets such as keys: shown, not hidden"
    } else {
        "\nSecrets such as keys: hidden"
    });
    message.push_str("\n\nAI conversations can hold your prompts, code and private folder names.\n\nChoose Yes only if you just asked for this in Code Hangar. No shows only the usual first part, with secrets hidden.");
    message
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_provider_set(
    facts: &hangar_api::AiProviderSetNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: change General AI?",
        &ai_provider_set_message(facts),
    )
}

/// One AI setting in the words of Settings › AI assistance (`aiOptionCopy.ts`, `AiAssist.tsx`).
#[cfg(feature = "agent_automation")]
fn ai_setting_lines(config: &hangar_api::AiProviderConfig) -> String {
    let option = match config.mode.as_str() {
        "off" => "Off (nothing is sent)".to_string(),
        "local" => "AI server on this PC".to_string(),
        "api" => "Online AI service".to_string(),
        "codex" => "Codex app sign-in".to_string(),
        other => dialog_safe_text(other),
    };
    let mut lines = option;
    if config.mode == "off" {
        return lines;
    }
    if config.mode != "codex" && !config.base_url.is_empty() {
        lines.push_str("\nAddress: ");
        lines.push_str(&dialog_safe_text(&config.base_url));
    }
    if !config.model.is_empty() {
        lines.push_str("\nModel: ");
        lines.push_str(&dialog_safe_text(&config.model));
    }
    if config.mode != "codex" {
        let format = match config.format.as_str() {
            "chat_completions" => "Chat Completions".to_string(),
            "messages_api" => "Messages API".to_string(),
            other => dialog_safe_text(other),
        };
        lines.push_str("\nRequest format: ");
        lines.push_str(&format);
    }
    lines
}

#[cfg(feature = "agent_automation")]
pub fn ai_provider_set_message(facts: &hangar_api::AiProviderSetNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Change where General AI gets its answers?\n\nNow: {}\n\nAfter Yes: {}",
        ai_setting_lines(&facts.current),
        ai_setting_lines(&facts.requested),
    );
    if let Some(exe) = &facts.codex_executable {
        let _ = write!(
            message,
            "\n\nThe Codex app Code Hangar will use:\nProgram: {}\nPublisher: {}",
            dialog_safe_text(&exe.canonical_path),
            dialog_safe_text(&exe.publisher),
        );
    }
    message.push_str("\n\nSaving sends no project text. Before any text goes to an online service, Windows asks you again.\n\nChoose Yes only if you just asked for this in Code Hangar. No keeps the current setting.");
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_backup_delete(facts: &BackupDeleteFacts) -> Result<bool, String> {
    windows_yes_no(
        if facts.already_gone {
            "Code Hangar: remove backup from Recovery?"
        } else {
            "Code Hangar: delete backup?"
        },
        &backup_confirmation_message(facts),
    )
}

/// The Windows question for "Forget this backup". It names the folder and says
/// plainly that nothing is deleted and that Code Hangar stops protecting those files.
#[cfg(feature = "mutation")]
pub fn confirm_backup_forget(facts: &BackupDeleteFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: forget this backup?",
        &forget_confirmation_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn forget_confirmation_message(facts: &BackupDeleteFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Forget the backup in this folder?\n\n{}\n\nIts list of files is gone, so Code Hangar can't tell which files there are its own. If you forget it, Code Hangar stops protecting the files in that folder. Cleanup checks, moves and deletes may then include them.",
        dialog_safe_text(&facts.folder)
    );
    // Files deleted earlier whose only copy is this backup, from the journal.
    if facts.only_copy_files > 0 {
        let files = count_text(facts.only_copy_files, "file", "files");
        let them = if facts.only_copy_files == 1 {
            "it"
        } else {
            "them"
        };
        // Files sent to the Recycle Bin are counted too, and may still be there.
        let recycled = if facts.recycled_files == 0 {
            ""
        } else if facts.only_copy_files == 1 {
            " It went to the Recycle Bin and may still be there."
        } else if facts.recycled_files >= facts.only_copy_files {
            " They went to the Recycle Bin and may still be there."
        } else {
            " Some of them went to the Recycle Bin and may still be there."
        };
        let _ = write!(
            message,
            "\n\nCode Hangar's records say this backup is the only way back for {files} you deleted. After you forget it, Code Hangar can't put {them} back.{recycled}\nOriginal folders:"
        );
        for group in facts.only_copy.iter().take(5) {
            let _ = write!(
                message,
                "\n- {} ({})",
                dialog_safe_text(&group.folder),
                count_text(group.files, "file", "files"),
            );
        }
        if facts.only_copy.len() > 5 {
            let _ = write!(
                message,
                "\n- and {} more folders, listed in Code Hangar",
                facts.only_copy.len() - 5
            );
        }
    }
    message.push_str("\n\nNothing is deleted. The folder and its files stay as they are.\n\nChoose Yes only if you just asked for this in Code Hangar. No keeps the backup as it is.");
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_permanent_delete(facts: &FinalRemoveNativeFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete permanently?",
        &permanent_confirmation_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_mutation_transfer(
    facts: &hangar_api::MutationTransferNativeFacts,
) -> Result<bool, String> {
    use std::fmt::Write;

    let backup = facts.operation == "backup";
    let files = if facts.file_count == 1 {
        "file"
    } else {
        "files"
    };
    let mut message = if backup {
        format!(
            "Copy {} {files} into a backup?\n\nFrom: {}\nInto: {}\nSize: {}",
            facts.file_count,
            dialog_safe_text(&facts.target_path),
            dialog_safe_text(&facts.destination.path),
            size_text(facts.total_bytes),
        )
    } else {
        format!(
            "Move {} {files} into Recovery?\n\nFrom: {}\nInto: {}\nSize: {}\nTheir backup is checked and stays where it is.",
            facts.file_count,
            dialog_safe_text(&facts.target_path),
            dialog_safe_text(&facts.destination.path),
            size_text(facts.total_bytes),
        )
    };
    if backup
        && matches!(
            facts.purpose.as_deref(),
            Some("delete" | "deletePastLinkHold")
        )
    {
        message.push_str("\nAfter every copy is checked, you confirm the delete separately.");
    }
    let _ = write!(
        message,
        "\n\nFiles (first {} of {}):",
        facts.sample_paths.len(),
        facts.file_count,
    );
    for path in &facts.sample_paths {
        let _ = write!(message, "\n- {}", dialog_safe_text(path));
    }
    if !facts.protected_paths.is_empty() {
        let _ = write!(
            message,
            "\n\nPrivate files included ({}, first 20):",
            facts.protected_paths.len()
        );
        for path in facts.protected_paths.iter().take(20) {
            let _ = write!(message, "\n- {}", dialog_safe_text(path));
        }
    }
    message.push_str("\n\nCode Hangar checks every file again after Yes; if anything changed, it stops and nothing is touched. No leaves every file as it is.");
    let title = if backup {
        "Code Hangar: copy files into a backup?"
    } else {
        "Code Hangar: move files into Recovery?"
    };
    windows_yes_no(title, &message)
}

/// "Back up, then delete" asks Windows once, for both steps: the backup
/// copies these files, and after every copy is checked the same files are
/// deleted. If the files change in between, the delete is asked again.
#[cfg(feature = "mutation")]
pub fn backup_then_delete_message(facts: &hangar_api::MutationTransferNativeFacts) -> String {
    use std::fmt::Write;

    let files = if facts.file_count == 1 {
        "file"
    } else {
        "files"
    };
    let mut message = format!(
        "Back up {} {files}, then delete them from the project?\n\nFrom: {}\nBackup into: {}\nSize: {}",
        facts.file_count,
        dialog_safe_text(&facts.target_path),
        dialog_safe_text(&facts.destination.path),
        size_text(facts.total_bytes),
    );
    let _ = write!(
        message,
        "\n\nFiles (first {} of {}):",
        facts.sample_paths.len(),
        facts.file_count,
    );
    for path in &facts.sample_paths {
        let _ = write!(message, "\n- {}", dialog_safe_text(path));
    }
    let _ = write!(
        message,
        "\n\nCode Hangar copies every file, checks each copy, then deletes the originals. The backup stays, so you can copy files back from it. To get a file back you copy it from the backup folder yourself: Code Hangar doesn't put it back for you. If any file changes or isn't copied, nothing is deleted until you look at the list again and press Delete. {}\n\nChoose Yes only if you checked the list in Code Hangar. No leaves every file as it is.",
        hangar_api::private_and_shared_sentence(facts.private_files, facts.protected_files, true)
    );
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_backup_then_delete(
    facts: &hangar_api::MutationTransferNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: back up, then delete?",
        &backup_then_delete_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_mutation_restore(
    facts: &hangar_api::MutationRestoreNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: restore files?",
        &mutation_restore_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn mutation_restore_message(facts: &hangar_api::MutationRestoreNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Restore this from the recovery folder?\n\nIt was at: {}\nRestore to: {}",
        dialog_safe_text(&facts.original_path),
        dialog_safe_text(&facts.destination_path),
    );
    if let Some(root) = &facts.destination_root {
        let _ = write!(
            message,
            "\nFolder you picked: {}",
            dialog_safe_text(&root.path)
        );
    }
    let _ = write!(
        message,
        "\nSize: {}\nThe copy in the recovery folder: {}",
        size_text(facts.held_bytes),
        dialog_safe_text(&facts.held.path),
    );
    if facts.destination_occupied {
        message.push_str("\n\nSomething is already at that place. Code Hangar won't overwrite it: the restore will stop and nothing is written.");
    }
    message.push_str("\n\nCode Hangar never overwrites a file that's already there. It checks the copy again after Yes; if it changed, nothing is restored.\n\nChoose Yes only if you just asked for this in Code Hangar. No moves nothing.");
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_recovery_resolve(
    pending: &hangar_core::RecoveryPending,
    decision: &str,
) -> Result<bool, String> {
    use std::fmt::Write;

    let several = pending.operations.len() != 1;
    // The words of the start-up dialog (`RecoveryRequiredDialog` in App.tsx) and of the stuck
    // Recycle Bin choices (`RECYCLE_STUCK_CHOICES` in InterruptedDeleteDialog.tsx).
    let (title, question, consequence) = match decision.trim().to_ascii_lowercase().as_str() {
        "rollback" => (
            if several {
                "Code Hangar: undo the unfinished actions?"
            } else {
                "Code Hangar: undo the unfinished action?"
            },
            if several {
                "Undo the unfinished actions?"
            } else {
                "Undo the unfinished action?"
            },
            "Code Hangar puts moved files back where it can. It never overwrites a file that's already there, and never continues the old action.",
        ),
        "recycle_put_back" => (
            "Code Hangar: put files back in the project?",
            "Put files back in the project?",
            "Code Hangar puts back each file Windows removed instead of sending, from its safety copy. Nothing is replaced and nothing is deleted.",
        ),
        "recycle_remove_safety_names" => (
            "Code Hangar: remove the extra safety copies?",
            "Remove the extra safety copies?",
            "Code Hangar removes its safety copy of each file that is safe in the Recycle Bin or the project. A file's only copy is never removed.",
        ),
        "recycle_keep_safety_copies" => (
            "Code Hangar: keep the safety copies and continue?",
            "Keep the safety copies and continue?",
            "Every safety copy stays in its folder as your own copy, and file actions turn back on. Nothing is deleted.",
        ),
        _ => {
            return Err(
                "Code Hangar refused an unknown recovery decision. Nothing was changed."
                    .to_string(),
            )
        }
    };
    let mut message = format!("{question}\n\n{consequence}");
    if pending.operations.iter().any(|operation| {
        matches!(
            operation.kind.as_str(),
            "delete_after_backup" | "delete_no_backup" | "recycle"
        )
    }) {
        message.push_str("\nA delete from Review & clean is only checked, never undone: Code Hangar won't delete any more or bring deleted files back.");
    }
    let _ = write!(
        message,
        "\n\nUnfinished {} ({}):",
        if several { "actions" } else { "action" },
        pending.operations.len()
    );
    for operation in pending.operations.iter().take(20) {
        let _ = write!(
            message,
            "\n- {}, {}: {} of {} done",
            unfinished_action_label(&operation.kind),
            unfinished_action_status(&operation.status),
            operation.done_items,
            count_text(operation.total_items, "file", "files"),
        );
        if operation.failed_items > 0 {
            let _ = write!(message, ", {} failed", operation.failed_items);
        }
        // Recovery › Past actions shows the same number.
        let _ = write!(message, " (action #{})", operation.id);
    }
    if pending.operations.len() > 20 {
        let _ = write!(message, "\n- and {} more", pending.operations.len() - 20);
    }
    message.push_str("\n\nCode Hangar checks everything again after Yes; if anything changed, it stops and nothing is touched.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.");
    windows_yes_no(title, &message)
}

/// An unfinished action's name, as the start-up dialog says it (`unfinishedActionLabel`).
#[cfg(feature = "mutation")]
fn unfinished_action_label(kind: &str) -> &'static str {
    match kind {
        "quarantine" => "Move to a recovery folder",
        "restore" => "Restore",
        // The journal's permanent-delete kinds (single and batch). Matched by prefix: the
        // command name itself stays out of this file (scripts/check-no-forbidden-code.mjs).
        kind if kind.starts_with("permanent_") => "Delete permanently",
        "delete_after_backup" => "Back up, then delete",
        "delete_no_backup" => "Delete permanently, no backup",
        "recycle" => "Send to the Recycle Bin",
        "backup" => "Back up",
        "object_archive" => "Safety archive",
        _ => "File action",
    }
}

/// Where an unfinished action stopped, as the start-up dialog says it (`unfinishedActionStatus`).
#[cfg(feature = "mutation")]
fn unfinished_action_status(status: &str) -> &'static str {
    match status {
        "waiting_for_uac" => "stopped while waiting for Windows permission",
        "verifying" => "stopped while checking the files",
        "planned" | "pending" => "stopped before it started",
        "executing" => "stopped partway",
        _ => "didn't finish",
    }
}

#[cfg(feature = "mutation")]
pub fn confirm_enable_final_remove() -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: let AI apps ask for permanent deletes?",
        "Let connected AI apps ask you to delete files permanently from a recovery folder?\n\nA request only waits in Code Hangar for you to look at. It deletes nothing by itself: each delete still needs your own confirmation in Windows and passes every safety check.\n\nYes turns this on. No leaves it off.",
    )
}

pub fn confirm_comment_edit(
    author: &str,
    current_body: &str,
    proposed_body: &str,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: edit this comment?",
        &comment_edit_message(author, current_body, proposed_body),
    )
}

fn comment_edit_message(author: &str, current_body: &str, proposed_body: &str) -> String {
    let after = hangar_core::question_text::question_safe_body(proposed_body);
    // Only the text as it was written is "exactly" what Yes saves. A long text, or one with
    // characters that can't be seen, is shown another way here and is saved as it was written.
    let saves = if after == proposed_body {
        "Yes changes only this comment, to exactly the new text above."
    } else {
        "Yes changes only this comment, to the new text as you wrote it. Above, a long text is shortened, and characters that can't be seen are written out."
    };
    format!(
        "Edit this comment?\n\nWritten by: {}\n\nText now:\n{}\n\nText after Yes:\n{}\n\n{saves} No leaves it as it is.",
        dialog_safe_text(author),
        hangar_core::question_text::question_safe_body(current_body),
        after,
    )
}

#[cfg(feature = "mutation")]
pub fn file_write_message(facts: &super::FileWriteNativeFacts) -> String {
    format!(
        "Save this change to the file?\n\nFile: {}\nChange: {}\nLines added: {}\nLines removed: {}\nFormat check: {}\nGit: {}\n\nBefore saving, Code Hangar keeps a previous version, so you can go back. It checks the file again after Yes; if it changed, nothing is saved.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.",
        dialog_safe_text(&facts.path),
        change_origin_text(&facts.origin),
        facts.preview.added_lines,
        facts.preview.removed_lines,
        dialog_safe_text(&facts.preview.validation.label),
        dialog_safe_text(&facts.preview.git_context.label),
    )
}

/// Turning on editing for one project: the one Windows question that covers
/// every save the person makes in it until editing is off again.
#[cfg(feature = "mutation")]
pub fn editing_session_message(project_name: &str, project_path: &str) -> String {
    format!(
        "Turn on editing for this project?\n\nProject: {}\nFolder: {}\n\nUntil you turn editing off, change project or close Code Hangar, the changes you review and save in Code Hangar are written to these files without asking again. Before each save Code Hangar shows the lines that change and keeps a previous version, so you can undo; if a file changed meanwhile, nothing is saved. Changes AI apps ask for still wait for your own approval.\n\nChoose Yes only if you just asked for this in Code Hangar. No leaves editing off.",
        dialog_safe_text(project_name),
        dialog_safe_text(project_path),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_editing_session(project_name: &str, project_path: &str) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: turn on editing?",
        &editing_session_message(project_name, project_path),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_file_write(facts: &super::FileWriteNativeFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: save change to the file?",
        &file_write_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn edit_snapshot_restore_message(facts: &hangar_api::EditSnapshotRestoreNativeFacts) -> String {
    format!(
        "Put this previous version back into the file?\n\n{}",
        edit_snapshot_restore_details(facts)
    )
}

/// What a restore of a previous version shows below its question.
#[cfg(feature = "mutation")]
fn edit_snapshot_restore_details(facts: &hangar_api::EditSnapshotRestoreNativeFacts) -> String {
    format!(
        "File: {}\nSaved: {}, before {}\nLines added by the restore: {}\nLines removed by the restore: {}\n\nCode Hangar saves the file’s current contents as a previous version first. It checks the file again after Yes; if it changed, nothing is restored.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.",
        dialog_safe_text(&facts.snapshot.path),
        when_text(&facts.snapshot.created_at),
        change_origin_text(&facts.snapshot.origin),
        facts.comparison.added_lines,
        facts.comparison.removed_lines,
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_edit_snapshot_restore(
    facts: &hangar_api::EditSnapshotRestoreNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: restore previous version?",
        &edit_snapshot_restore_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn ai_session_undo_message(facts: &hangar_api::AiSessionUndoNativeFacts) -> String {
    format!(
        "Undo the AI's changes to this file?\n\nThe file goes back to how it was before the first of {}, made from {} to {}.\n\n{}",
        count_text(facts.session.edit_count, "AI edit", "AI edits"),
        when_text(&facts.session.started_at),
        when_text(&facts.session.last_edit_at),
        edit_snapshot_restore_details(&facts.restore),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_session_undo(
    facts: &hangar_api::AiSessionUndoNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: undo AI changes?",
        &ai_session_undo_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn ai_suggestion_apply_message(facts: &hangar_api::AiSuggestionApplyFacts) -> String {
    format!(
        "Save this AI suggestion to the file?\n\nFile: {}\nWhat it changes: {}\nLines added: {}\nLines removed: {}\nFormat check: {}\nGit: {}\n\nBefore saving, Code Hangar keeps a previous version, so you can go back. It checks again after Yes; if the file or the suggestion changed, nothing is saved.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.",
        dialog_safe_text(&facts.path),
        dialog_safe_text(&facts.proposal.summary),
        facts.preview.added_lines,
        facts.preview.removed_lines,
        dialog_safe_text(&facts.preview.validation.label),
        dialog_safe_text(&facts.preview.git_context.label),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_suggestion_apply(
    facts: &hangar_api::AiSuggestionApplyFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: apply AI suggestion?",
        &ai_suggestion_apply_message(facts),
    )
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

pub fn shell_integration_change_message(facts: &super::ShellChangeNativeFacts) -> String {
    use std::fmt::Write;

    // The labels of Settings › System › Windows and File Explorer.
    let mut message = format!(
        "Change how Code Hangar shows up in File Explorer?\n\nOffer Code Hangar for Markdown files: {} (now {})\nAdd to the right-click menu: {} (now {})\nProgram: {}",
        on_off(facts.markdown_registered == Some(true)),
        on_off(facts.current.markdown_registered),
        on_off(facts.context_menu_registered == Some(true)),
        on_off(facts.current.context_menu_registered),
        dialog_safe_text(&facts.executable_path),
    );
    if let Some(owner) = facts.current.owner_executable.as_deref() {
        if owner != facts.executable_path {
            let _ = write!(
                message,
                "\nSet up now for another copy of Code Hangar: {}",
                dialog_safe_text(owner)
            );
        }
    }
    message.push_str("\n\nThis changes only Code Hangar's own entries, for your Windows account. It doesn't change your default apps.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.");
    message
}

pub fn confirm_shell_integration_change(
    facts: &super::ShellChangeNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: change File Explorer options?",
        &shell_integration_change_message(facts),
    )
}

pub fn background_startup_change_message(facts: &super::ShellChangeNativeFacts) -> String {
    use std::fmt::Write;

    let turn_on = facts.run_at_login == Some(true);
    let mut message = format!(
        "Turn {} Start quietly with Windows?\n\nProgram: {}\nNow: {}",
        on_off(turn_on),
        dialog_safe_text(&facts.executable_path),
        on_off(facts.current.run_at_login),
    );
    if facts.current.run_at_login && !facts.current.run_at_login_owned_by_current_edition {
        let _ = write!(
            message,
            ", for another copy of Code Hangar: {}",
            dialog_safe_text(
                facts
                    .current
                    .run_at_login_owner_executable
                    .as_deref()
                    .unwrap_or("not known")
            )
        );
    }
    message.push_str(if turn_on {
        "\n\nCode Hangar then starts hidden near the clock when you sign in to Windows, and keeps your project list up to date."
    } else {
        "\n\nCode Hangar no longer starts when you sign in to Windows."
    });
    message.push_str(" This changes only Code Hangar's own entry, for your Windows account.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.");
    message
}

pub fn confirm_background_startup_change(
    facts: &super::ShellChangeNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        if facts.run_at_login == Some(true) {
            "Code Hangar: start quietly with Windows?"
        } else {
            "Code Hangar: stop starting with Windows?"
        },
        &background_startup_change_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn app_removal_message(facts: &super::AppRemovalProjectNativeFacts) -> String {
    format!(
        "Remove {} from your AI apps' project lists?\n\nFolder: {}\nApps Code Hangar looks in: {}{}\nBackups of the lists go to: {}\n\nCode Hangar backs up each app's list before changing it, so you can restore it from Recovery. Your project folder and its files stay where they are. An app that is open may refuse the change.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.",
        dialog_safe_text(&facts.project_name),
        dialog_safe_text(&facts.project_path),
        facts
            .supported_apps
            .iter()
            .map(|app| dialog_safe_text(app))
            .collect::<Vec<_>>()
            .join(", "),
        if facts.wsl_scan_enabled {
            ", also inside WSL"
        } else {
            ""
        },
        dialog_safe_text(&facts.recovery_folder),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_app_removal(facts: &super::AppRemovalProjectNativeFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove from AI apps' project lists?",
        &app_removal_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn app_removal_records_message(
    facts: &super::AppRemovalRecordsNativeFacts,
    page: usize,
) -> String {
    use std::fmt::Write;

    const PER_PAGE: usize = 8;
    let pages = facts.records.len().div_ceil(PER_PAGE);
    let start = page * PER_PAGE;
    let end = (start + PER_PAGE).min(facts.records.len());
    let mut message = format!(
        "Remove these entries for {} from your AI apps?\n\nFolder: {}\nEntries: {}\nPage {} of {} (entries {} to {}):",
        dialog_safe_text(&facts.project.project_name),
        dialog_safe_text(&facts.project.project_path),
        facts.records.len(),
        page + 1,
        pages,
        start + 1,
        end,
    );
    for record in &facts.records[start..end] {
        let what = match record.kind.as_str() {
            "file" => "a file",
            "dir" => "a folder",
            "db_rows" => "entries in the app's own data file",
            _ => "an entry in the app's settings file",
        };
        let _ = write!(
            message,
            "\n- {}, {what}: {}\n  Backup: {}",
            app_display_name(&record.app),
            dialog_safe_text(&record.original_path),
            if record.backup_path.is_empty() {
                "kept inside Code Hangar's Recovery records".to_string()
            } else {
                dialog_safe_text(&record.backup_path)
            },
        );
    }
    if page + 1 < pages {
        message.push_str("\n\nYes shows the next page. No leaves every app's list as it is.");
    } else {
        message.push_str("\n\nCode Hangar backs up each entry before it changes anything, so you can restore it from Recovery. Yes removes only these entries. No leaves every app's list as it is.");
    }
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_app_removal_records(
    facts: &super::AppRemovalRecordsNativeFacts,
) -> Result<bool, String> {
    if facts.records.is_empty() {
        return Err("There are no exact AI app records to authorize.".to_string());
    }
    const PER_PAGE: usize = 8;
    for page in 0..facts.records.len().div_ceil(PER_PAGE) {
        if !windows_yes_no(
            "Code Hangar: remove entries from AI apps?",
            &app_removal_records_message(facts, page),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(feature = "mutation")]
pub fn app_removal_restore_message(facts: &super::AppRemovalRestoreNativeFacts) -> String {
    use std::fmt::Write;

    let mut message = format!(
        "Put {} back in your AI apps' project lists?\n\nRemoved: {}\nBackups in: {}\nEntries ({}):",
        dialog_safe_text(&facts.entry.project_name),
        unix_time_text(facts.entry.removed_at_unix),
        dialog_safe_text(&facts.recovery_folder),
        facts.entry.records.len(),
    );
    for record in facts.entry.records.iter().take(12) {
        let _ = write!(
            message,
            "\n- {}: {}{}",
            app_display_name(&record.app),
            dialog_safe_text(&record.original_path),
            if record.restored {
                " (already restored)"
            } else {
                ""
            },
        );
    }
    if facts.entry.records.len() > 12 {
        let _ = write!(message, "\n- and {} more", facts.entry.records.len() - 12);
    }
    message.push_str("\n\nCode Hangar checks each backup before it restores it. It never overwrites a file or folder that's there again; those stay in Recovery. This restores no project files.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.");
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_app_removal_restore(
    facts: &super::AppRemovalRestoreNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: restore AI apps' project lists?",
        &app_removal_restore_message(facts),
    )
}

pub fn confirm_comment_delete(author: &str, body: &str) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete this comment?",
        &format!(
            "Delete this comment permanently?\n\nWritten by: {}\n\nText:\n{}\n\nThis can't be undone. Yes deletes only this comment. No keeps it.",
            dialog_safe_text(author),
            hangar_core::question_text::question_safe_body(body),
        ),
    )
}

pub fn confirm_kept_note_delete(
    folder: &str,
    item_path: &str,
    preview: &str,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete this kept note?",
        &format!(
            "Delete this kept note permanently?\n\nFrom the removed project folder: {}\nOn: {}\n\nText:\n{}\n\nThis can't be undone. Yes deletes only this note. No keeps it.",
            dialog_safe_text(folder),
            if item_path.is_empty() {
                "the project".to_string()
            } else {
                dialog_safe_text(item_path)
            },
            dialog_safe_text(preview),
        ),
    )
}

pub fn confirm_kept_notes_folder_delete(folder: &str, count: usize) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete these kept notes?",
        &format!(
            "Delete all {count} kept {} for this removed project permanently?\n\nRemoved project folder: {}\n\nThis can't be undone. Yes deletes only the notes listed for this folder now. No keeps them.",
            if count == 1 { "note" } else { "notes" },
            dialog_safe_text(folder),
        ),
    )
}

pub fn unregister_delete_notes_message(
    target_kind: &str,
    target_path: &str,
    project_count: usize,
    notes_and_comments: u64,
    unkeepable_notes: u64,
    review_history: bool,
) -> String {
    let mut message = format!(
        "Remove this {target_kind} from Code Hangar and delete its notes and comments?\n\nFolder: {}\nProjects removed from Code Hangar's list: {project_count}\nNotes and comments deleted: {notes_and_comments}",
        dialog_safe_text(target_path),
    );
    if unkeepable_notes > 0 {
        use std::fmt::Write;
        let _ = write!(
            message,
            "\nComments outside the project folder, also deleted: {unkeepable_notes}"
        );
    }
    if review_history {
        message.push_str("\nIts review marks are erased too.");
    }
    message.push_str(UNREGISTER_CLOSING);
    message
}

const UNREGISTER_CLOSING: &str = "\n\nYour files stay where they are. The notes and comments can't be recovered in Code Hangar.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing.";

pub fn unregister_delete_notes_authorized_message(
    target_kind: &str,
    facts: &hangar_api::ProjectRemovalAuthorizationFacts,
) -> String {
    let mut message = unregister_delete_notes_message(
        target_kind,
        &facts.project_path,
        1,
        facts.notes_and_comments,
        facts.unkeepable_notes,
        facts.review_history,
    );
    // The extra lines belong with the facts, above the closing paragraph.
    let closing = message
        .rfind(UNREGISTER_CLOSING)
        .map(|at| message.split_off(at))
        .unwrap_or_default();
    if facts.example_project {
        message.push_str("\nThis is an example project.");
    }
    message.push_str("\nIf notes are added while this question is open, Code Hangar asks again.");
    message.push_str(&closing);
    message
}

pub fn confirm_unregister_delete_notes_authorized(
    target_kind: &str,
    facts: &hangar_api::ProjectRemovalAuthorizationFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove it and delete its notes?",
        &unregister_delete_notes_authorized_message(target_kind, facts),
    )
}

#[cfg(feature = "mutation")]
pub fn project_versions_delete_message(facts: &hangar_api::ProjectVersionsDeleteFacts) -> String {
    use std::fmt::Write;

    let project = match facts.project_id {
        None => "all your projects".to_string(),
        Some(_) => facts
            .targets
            .iter()
            .find_map(|target| target.project_name.as_deref())
            .map_or_else(|| "this project".to_string(), dialog_safe_text),
    };
    let which = match (facts.older_than_days, &facts.cutoff_at) {
        (Some(days), Some(cutoff)) => format!(
            "saved more than {} ago (before {})",
            count_text(u64::from(days), "day", "days"),
            when_text(cutoff)
        ),
        (Some(days), None) => {
            format!(
                "saved more than {} ago",
                count_text(u64::from(days), "day", "days")
            )
        }
        (None, _) => "all of them".to_string(),
    };
    let mut message = format!(
        "Delete {} permanently?\n\nFrom: {project}\nWhich: {which}\nFiles they belong to: {}\nSize: {}\n\nVersions (first {} of {}):",
        count_text(facts.targets.len() as u64, "previous version", "previous versions"),
        facts.files,
        size_text(facts.bytes),
        facts.targets.len().min(5),
        facts.targets.len(),
    );
    for target in facts.targets.iter().take(5) {
        let _ = write!(message, "\n- {}", dialog_safe_text(&target.recorded_path));
    }
    message.push_str("\n\nCode Hangar deletes only its own saved copies. Your project files aren't touched. These versions can't be restored after this.\n\nChoose Yes only if you just asked for this in Code Hangar. No keeps them.");
    message
}

#[cfg(feature = "mutation")]
pub fn confirm_project_versions_delete(
    facts: &hangar_api::ProjectVersionsDeleteFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete previous versions?",
        &project_versions_delete_message(facts),
    )
}

#[cfg(feature = "mutation")]
pub fn unlinked_previous_version_delete_message(
    facts: &hangar_api::UnlinkedPreviousVersion,
) -> String {
    // The reasons in the words of UnlinkedPreviousVersions.tsx.
    let why = match facts.reason.as_str() {
        hangar_api::UNLINKED_PROJECT_NOT_LISTED => {
            "Its project isn't in your list. If you add the project back later, this version won't come back.".to_string()
        }
        hangar_api::UNLINKED_FILE_NOT_FOUND => {
            "Its project is back, but no file is at this place any more.".to_string()
        }
        other => dialog_safe_text(other),
    };
    format!(
        "Delete this previous version permanently?\n\nFile it came from: {}\nSaved: {}, before {}\nSize: {}\n\n{why}\n\nCode Hangar deletes only its own saved copy. Your project files aren't touched. This can't be undone.\n\nChoose Yes only if you just asked for this in Code Hangar. No keeps it in Recovery.",
        dialog_safe_text(&facts.path),
        when_text(&facts.created_at),
        change_origin_text(&facts.origin),
        size_text(facts.bytes),
    )
}

#[cfg(feature = "mutation")]
pub fn confirm_unlinked_previous_version_delete(
    facts: &hangar_api::UnlinkedPreviousVersion,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete previous version?",
        &unlinked_previous_version_delete_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn annotation_delete_message(facts: &hangar_api::AiAnnotationDeleteFacts) -> String {
    let annotation = &facts.annotation;
    // The passage states of AiLearningTools.tsx (`ANCHOR_STATE_LABEL`).
    let passage = match annotation.anchor_state.as_str() {
        "current" => "Still matches".to_string(),
        "moved" => "Passage moved".to_string(),
        "ambiguous" => "Matches several places".to_string(),
        "stale" => "Passage changed".to_string(),
        "unchecked" => "Not checked yet".to_string(),
        other => dialog_safe_text(other),
    };
    format!(
        "Delete this note permanently?\n\nLines: {} to {}\nPassage: {passage}\n\nNote:\n{}\n\nThe file itself isn't changed. This can't be undone. Yes deletes only this note. No keeps it.",
        annotation.line_start,
        annotation.line_end,
        hangar_core::question_text::question_safe_body(&annotation.note),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_annotation_delete(
    facts: &hangar_api::AiAnnotationDeleteFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: delete this note?",
        &annotation_delete_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn key_clear_message(label: &str, saved_for: Option<&str>) -> String {
    let used_for = saved_for.map_or_else(
        || "Used for: no known service".to_string(),
        |service| format!("Used for: {}", dialog_safe_text(service)),
    );
    format!(
        "Remove the saved API key for {}?\n\n{}\n\nThe key itself is never shown. Code Hangar deletes it from Windows Credential Manager. This can't be undone in Code Hangar: you'll need to type the key again. Yes removes only this key. No keeps it.",
        dialog_safe_text(label),
        used_for,
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_key_clear(label: &str, saved_for: Option<&str>) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove saved key?",
        &key_clear_message(label, saved_for),
    )
}

#[cfg(feature = "agent_automation")]
fn general_key_clear_message(hosts: &[String], unidentified: bool) -> String {
    let mut services: Vec<String> = hosts.iter().map(|host| dialog_safe_text(host)).collect();
    if unidentified {
        services.push("Service unknown (saved by an earlier version or unrecognised)".into());
    }
    format!(
        "Remove all saved General AI keys from this PC?\n\nAffected services:\n{}\n\nYes clears all these General AI credentials from Windows Credential Manager. You will need to enter the keys again to use these services in Code Hangar. The keys stay valid at the services. No keeps them.",
        services.join("\n"),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_general_key_clear(hosts: &[String], unidentified: bool) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove all General AI keys?",
        &general_key_clear_message(hosts, unidentified),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_waiting_key_accept(
    facts: &hangar_api::key_requests::KeyImportAcceptFacts,
) -> Result<bool, String> {
    let destination = facts.destination.as_deref().map_or_else(
        || "the service this entry always uses".to_string(),
        dialog_safe_text,
    );
    windows_yes_no(
        "Code Hangar: use the waiting key?",
        &format!(
            "Use the waiting API key for {}?\n\nWaiting in Windows Credential Manager as: {}\nUsed for: {}{}\n\nThe key itself is never shown. Yes copies only this waiting key into place. The waiting copy stays in Credential Manager, because Code Hangar can't delete it safely there: remove it yourself when you're done. No changes no key.",
            dialog_safe_text(&facts.label),
            dialog_safe_text(&facts.target),
            destination,
            if facts.replaces_saved_key {
                "\nIt replaces the key saved now, which can't be recovered after this."
            } else {
                ""
            },
        ),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_credential_replacement(
    label: &str,
    destination: Option<&str>,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: replace saved key?",
        &format!(
            "Replace the API key saved for {}?\n\nUsed for: {}\n\nThe keys themselves are never shown. Code Hangar can't recover the key saved now after this. Yes replaces only this key. No keeps it.",
            dialog_safe_text(label),
            destination.map(dialog_safe_text).unwrap_or_else(|| "the service this entry always uses".to_string()),
        ),
    )
}

pub fn confirm_start_over(project_count: usize, keep_recovery: bool) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: start over?",
        &start_over_message(project_count, keep_recovery),
    )
}

pub fn start_over_message(project_count: usize, keep_recovery: bool) -> String {
    // The two choices of Start over, as the dialog names them.
    let recovery = if keep_recovery {
        "Keep Recovery: Code Hangar keeps what it needs to restore files already in recovery folders, AI apps' project lists and previous versions of edited files."
    } else {
        "Erase Recovery too: files in recovery folders stay on disk, but Code Hangar can no longer restore them. This can't be undone."
    };
    format!(
        "Start over and forget your {}?\n\n{recovery}\n\nCode Hangar forgets your projects, with their notes, comments and review marks, and restarts with the example projects. Your project folders aren't touched. API keys saved in Windows stay.\n\nYes sets this up for the next restart. No changes nothing.",
        count_text(project_count as u64, "project", "projects"),
    )
}

pub fn confirm_restart_for_start_over(keep_recovery: Option<bool>) -> Result<bool, String> {
    let recovery = match keep_recovery {
        Some(true) => "Recovery is kept.",
        Some(false) => "Recovery is erased too.",
        None => "Code Hangar couldn't read all of the start over you chose, so it applies it only if it can do so safely.",
    };
    windows_yes_no(
        "Code Hangar: restart and finish starting over?",
        &format!(
            "Restart Code Hangar now to finish starting over?\n\n{recovery}\n\nYes closes Code Hangar and opens it again. No leaves the start over waiting, and Code Hangar stays open."
        ),
    )
}

pub fn restart_for_shrink_message() -> &'static str {
    "Restart Code Hangar now to shrink its data file?\n\nCode Hangar closes and shrinks its own data file before opening again. It needs free disk space about the size of the data file, and a lot of memory. It can take several minutes. Nothing is removed, and your project files aren't touched.\n\nChoose Yes only if you just asked for this in Code Hangar. No leaves the shrink waiting for the next start, and Code Hangar stays open."
}

pub fn confirm_restart_for_shrink() -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: restart and shrink its data file?",
        restart_for_shrink_message(),
    )
}

#[cfg(feature = "agent_automation")]
pub fn second_opinion_message(
    source: &str,
    answered_by: &str,
    destination: &str,
    request_bytes: usize,
    request_digest: &str,
    evidence_fingerprint: &str,
) -> String {
    // The request stays bound by the caller (it compares the whole request before this
    // question); the person reads who gets it, where it goes and how big it is.
    let _ = (source, request_digest, evidence_fingerprint);
    let where_to = match destination {
        "typesafe" => "TypeSafe's Jev service, over the internet".to_string(),
        "openrouter" => "OpenRouter, over the internet".to_string(),
        "this_pc" => "an AI server on this PC. It stays on this PC".to_string(),
        "internet" => "an online AI service, over the internet".to_string(),
        "codex" => "OpenAI over the internet, through your installed Codex app".to_string(),
        other => dialog_safe_text(other),
    };
    format!(
        "Send the cleanup check's findings for a second opinion?\n\nAnswered by: {}\nSent to: {where_to}.\nSize: {}\n\nYou can see exactly what will be sent in Code Hangar. A second opinion never moves or deletes files.\n\nChoose Yes only if you just asked for this in Code Hangar. No sends nothing.",
        dialog_safe_text(answered_by),
        size_text(request_bytes as u64),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_second_opinion_send(
    source: &str,
    answered_by: &str,
    destination: &str,
    request_bytes: usize,
    request_digest: &str,
    evidence_fingerprint: &str,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: ask for a second opinion?",
        &second_opinion_message(
            source,
            answered_by,
            destination,
            request_bytes,
            request_digest,
            evidence_fingerprint,
        ),
    )
}

#[cfg(feature = "agent_automation")]
pub fn agent_approval_message(
    facts: &hangar_api::AgentRequestNativeFacts,
    inputs: &hangar_api::ResolveInputs,
    page: usize,
) -> String {
    use std::fmt::Write;

    let request = &facts.request;
    let app = dialog_safe_text(&request.agent_name);
    // What the app asks, in the words of Settings › Connected AI apps (`describeRequest`).
    let asks = match request.kind.as_str() {
        "comment_edit" => "edit a comment".to_string(),
        "comment_delete" => "delete a comment".to_string(),
        "read_body" => "read one file's contents for 10 minutes".to_string(),
        "backup_protected" => {
            "back up files, including private files such as .env or keys".to_string()
        }
        "move_to_holding" => "move files to a recovery folder".to_string(),
        "final_remove" => "delete files from a recovery folder for good".to_string(),
        "ai_add_folder" => "add a folder to your projects and scan it".to_string(),
        "ai_backup" => "back up files into your backup folder for AI requests".to_string(),
        "ai_move" => {
            "back up files, then move them to your recovery folder for AI requests".to_string()
        }
        "ai_delete" => {
            "delete files (Windows asks again with the exact list before anything is deleted)"
                .to_string()
        }
        "ai_setting" => "change a folder in your AI request settings".to_string(),
        other => format!("do this: {}", dialog_safe_text(other)),
    };
    let mut message = format!(
        "Approve this request from {app}?\n\n{app} wants to {asks}.\n\nProject folder: {}\nFiles: {}",
        dialog_safe_text(facts.project_path.as_deref().unwrap_or("not known")),
        facts.target_count,
    );
    if request.cross_scope {
        let _ = write!(
            message,
            "\nThis is outside the projects you gave {app}. You allow it anyway: {}",
            if inputs.cross_scope_authorized {
                "yes"
            } else {
                "no"
            },
        );
    }
    let pages = facts
        .target_paths
        .len()
        .div_ceil(CONNECTOR_PROJECTS_PER_PAGE);
    let start = page * CONNECTOR_PROJECTS_PER_PAGE;
    let end = (start + CONNECTOR_PROJECTS_PER_PAGE).min(facts.target_paths.len());
    let _ = write!(
        message,
        "\n\n{} (page {} of {}, {} to {} of {}):",
        if facts.target_paths_complete {
            "Files"
        } else {
            "What it covers (not every file is listed here)"
        },
        page + 1,
        pages,
        start + 1,
        end,
        facts.target_paths.len(),
    );
    for path in &facts.target_paths[start..end] {
        let _ = write!(message, "\n- {}", dialog_safe_text(path));
    }
    // Text from the app is never shown here, only how long it is; Code Hangar shows it.
    for (label, text) in [
        ("Its note", request.detail.as_deref()),
        ("New comment text", request.proposed_body.as_deref()),
        ("Request details", request.payload_json.as_deref()),
        ("Comment text now", request.current_body.as_deref()),
    ] {
        if let Some(text) = text {
            let _ = write!(
                message,
                "\n{label}: {}, shown in Code Hangar",
                count_text(text.chars().count() as u64, "character", "characters"),
            );
        }
    }
    for (label, value) in [
        ("Backup folder", inputs.backup_dir.as_deref()),
        ("Recovery folder", inputs.holding_root.as_deref()),
    ] {
        if let Some(value) = value {
            let _ = write!(message, "\n{label}: {}", dialog_safe_text(value));
        }
    }
    if inputs.include_protected_opt_in {
        message.push_str("\nPrivate files such as .env or keys are included.");
    }
    message.push_str(if page + 1 < pages {
        "\n\nYes shows the next page. No leaves the request waiting."
    } else {
        "\n\nYes lets Code Hangar do this for you, as you. No leaves the request waiting."
    });
    message
}

#[cfg(feature = "agent_automation")]
pub fn confirm_agent_approval(
    facts: &hangar_api::AgentRequestNativeFacts,
    inputs: &hangar_api::ResolveInputs,
) -> Result<bool, String> {
    confirm_agent_approval_pages(facts, inputs, |message| {
        windows_yes_no("Code Hangar: approve an AI app's request?", message)
    })
}

#[cfg(feature = "agent_automation")]
fn confirm_agent_approval_pages(
    facts: &hangar_api::AgentRequestNativeFacts,
    inputs: &hangar_api::ResolveInputs,
    mut ask: impl FnMut(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    if facts.target_count == 0
        || facts.target_paths.is_empty()
        || facts.project_path.is_none()
        || facts.project_identity.is_none()
        || (matches!(
            facts.request.kind.as_str(),
            "backup_protected" | "move_to_holding"
        ) && facts.plan_identity.is_none())
    {
        return Err(
            "The connected app request could not be verified. Nothing was approved.".to_string(),
        );
    }
    for page in 0..facts
        .target_paths
        .len()
        .div_ceil(CONNECTOR_PROJECTS_PER_PAGE)
    {
        if !ask(&agent_approval_message(facts, inputs, page))? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(feature = "agent_automation")]
pub fn confirm_connector_setting(title: &str, message: &str) -> Result<bool, String> {
    windows_yes_no(title, message)
}

/// Ask about every requested backup before starting any deletion.
#[cfg(feature = "agent_automation")]
pub fn confirm_ai_purge_backups(
    facts: &[hangar_api::ai_purge::AiPurgeBackupFacts],
    mut ask: impl FnMut(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    use std::fmt::Write;
    if facts.is_empty() {
        return Ok(false);
    }
    let pages = facts.chunks(10);
    let page_count = pages.len();
    for (index, page) in pages.enumerate() {
        let mut message = format!(
            "Delete {} permanently? AI apps asked for this.\n",
            count_text(facts.len() as u64, "backup", "backups"),
        );
        if page_count > 1 {
            let _ = writeln!(message, "\nPage {} of {page_count}", index + 1);
        }
        for item in page {
            let _ = write!(
                message,
                "\n- {} ({}, {}; asked by {})",
                dialog_safe_text(&item.facts.folder),
                count_text(item.facts.files, "file", "files"),
                size_text(item.facts.bytes),
                dialog_safe_text(&item.app_name),
            );
            let warning = hangar_api::backup_loss_warning(&item.facts);
            if !warning.is_empty() {
                let _ = write!(message, "\n  {warning}");
            }
        }
        if index + 1 < page_count {
            message.push_str("\n\nYes shows the next page. No keeps every backup.");
        } else {
            message.push_str(
                "\n\nThis can't be undone. Yes deletes every listed backup. No keeps every backup.",
            );
        }
        if !ask(&message)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(feature = "agent_automation")]
const CONNECTOR_PROJECTS_PER_PAGE: usize = 10;

#[cfg(feature = "agent_automation")]
pub fn connector_config_message(
    facts: &hangar_api::McpConfigNativeFacts,
    registering: bool,
    page: usize,
) -> String {
    use std::fmt::Write;

    let app = dialog_safe_text(&facts.host_label);
    let mut message = if registering {
        format!("Connect Code Hangar to {app}?")
    } else {
        format!("Disconnect {app} from Code Hangar?")
    };
    let _ = write!(
        message,
        "\n\n{app}'s settings file: {}",
        dialog_safe_text(&facts.config_path)
    );
    if registering && !facts.config_exists {
        message.push_str("\nIt doesn't exist yet, so Code Hangar creates it.");
    }
    if registering && facts.registered {
        message.push_str("\nCode Hangar is already connected there. This sets it up again with a new access key.");
    }
    if registering {
        let pages = facts.project_count.div_ceil(CONNECTOR_PROJECTS_PER_PAGE);
        let start = page * CONNECTOR_PROJECTS_PER_PAGE;
        let end = (start + CONNECTOR_PROJECTS_PER_PAGE).min(facts.project_count);
        let _ = write!(
            message,
            "\nProjects it may see: {}\nPage {} of {} (projects {} to {} of {}):",
            facts.project_count,
            page + 1,
            pages,
            start + 1,
            end,
            facts.project_count,
        );
        for project in &facts.projects[start..end] {
            let _ = write!(
                message,
                "\n- {}\n  Folder: {}",
                dialog_safe_text(&project.name),
                dialog_safe_text(&project.path),
            );
        }
        let _ = write!(
            message,
            "\n\n{app} may then read these projects as Code Hangar shows them, file contents included; private files stay hidden unless you say yes. It can change something only while Let AI apps make changes is on, and write comments only while Let AI apps write comments is on. Pause all AI changes stops both. Code Hangar backs up the settings file before it adds its own entry."
        );
        if page + 1 < pages {
            message.push_str("\n\nYes shows the next page. No cancels the whole connection.");
        } else {
            let _ = write!(
                message,
                "\n\nYes connects {app} after you have seen every page. No cancels the whole connection."
            );
        }
    } else {
        let _ = write!(
            message,
            "\n\nCode Hangar removes only its own entry from that file, and {app} loses its access.\n\nChoose Yes only if you just asked for this in Code Hangar. No changes nothing."
        );
    }
    message
}

#[cfg(feature = "agent_automation")]
pub fn confirm_connector_config(
    facts: &hangar_api::McpConfigNativeFacts,
    registering: bool,
) -> Result<bool, String> {
    if !registering {
        return windows_yes_no(
            "Code Hangar: disconnect AI app?",
            &connector_config_message(facts, false, 0),
        );
    }
    confirm_connector_project_pages(facts, |message| {
        windows_yes_no("Code Hangar: connect AI app?", message)
    })
}

/// The permission labels of Settings › Connected AI apps (`AUTOMATION_SCOPE_OPTIONS` in
/// `SettingsView.tsx`), so the Windows question repeats what the person ticked instead of
/// the ids. An id this build doesn't know is shown as itself.
#[cfg(feature = "agent_automation")]
fn automation_scope_label(scope: &str) -> &str {
    match scope {
        "read_structure" => "See project files and folders",
        "read_graph" => "See file links and cleanup findings",
        "read_body" => "Read file contents",
        "comments_read" => "Read comments",
        "comments_write" => "Write its own comments",
        "build_plan" => "Run a cleanup check",
        "execute_plan" => "Make changes and ask to delete",
        "history_search" => "Search project conversations",
        other => other,
    }
}

#[cfg(feature = "agent_automation")]
pub fn automation_registration_message(
    facts: &hangar_api::AutomationRegistrationNativeFacts,
    page: usize,
) -> String {
    use std::fmt::Write;

    let pages = facts.projects.len().div_ceil(CONNECTOR_PROJECTS_PER_PAGE);
    let start = page * CONNECTOR_PROJECTS_PER_PAGE;
    let end = (start + CONNECTOR_PROJECTS_PER_PAGE).min(facts.projects.len());
    let mut message = format!(
        "Create an access key for {}?\n\nWhat it may do ({}):",
        dialog_safe_text(&facts.name),
        facts.scopes.len(),
    );
    for scope in &facts.scopes {
        // The same words the person ticked on the page.
        let _ = write!(
            message,
            "\n- {}",
            dialog_safe_text(automation_scope_label(scope))
        );
    }
    let _ = write!(
        message,
        "\n\nWhich projects it may see ({}), page {} of {} (projects {} to {}):",
        facts.projects.len(),
        page + 1,
        pages,
        start + 1,
        end,
    );
    for project in &facts.projects[start..end] {
        let _ = write!(
            message,
            "\n- {}\n  Folder: {}",
            dialog_safe_text(&project.name),
            dialog_safe_text(&project.path),
        );
    }
    if page + 1 < pages {
        message.push_str("\n\nYes shows the next page. No creates nothing.");
    } else {
        message.push_str("\n\nThe key works until you remove access. Yes creates it, for every project on these pages. No creates nothing.");
    }
    message
}

#[cfg(feature = "agent_automation")]
pub fn confirm_automation_register(
    facts: &hangar_api::AutomationRegistrationNativeFacts,
) -> Result<bool, String> {
    confirm_automation_registration_pages(facts, |message| {
        windows_yes_no("Code Hangar: create an access key?", message)
    })
}

#[cfg(feature = "agent_automation")]
pub fn automation_agent_action_message(
    facts: &hangar_core::AutomationAgentActionFacts,
) -> Result<String, String> {
    // The same words the person ticked (as in the access key question).
    let scopes = facts
        .agent
        .scopes
        .iter()
        .map(|scope| dialog_safe_text(automation_scope_label(scope)))
        .collect::<Vec<_>>()
        .join(", ");
    let scopes = if scopes.is_empty() {
        "nothing".to_string()
    } else {
        scopes
    };
    let projects = facts.agent.project_ids.len() as u64;
    let last_used = facts
        .agent
        .last_seen_at
        .as_deref()
        .map(when_text)
        .unwrap_or_else(|| "never".to_string());
    match facts.action.as_str() {
        "revoke" if facts.agent.enabled => {
            let mut message = format!(
                "Remove access for {}?\n\nWhat it may do: {scopes}\nProjects it may see: {projects}\nCreated: {}\nLast used: {last_used}\n",
                dialog_safe_text(&facts.agent.name),
                when_text(&facts.agent.created_at),
            );
            if facts.active_read_grants > 0 {
                message.push_str(&format!(
                    "\nIts permission to read {} ends now.",
                    count_text(facts.active_read_grants, "file", "files")
                ));
            }
            if facts.comments_to_tombstone > 0 {
                message.push_str(&format!(
                    "\nIts {} stay, marked as from a tool whose access was removed.",
                    count_text(facts.comments_to_tombstone, "comment", "comments")
                ));
            }
            message.push_str(&format!(
                "\nIts {} in the activity list stay.\n\nYes removes its access now. No keeps its access as it is.",
                count_text(facts.activity_entries, "entry", "entries")
            ));
            Ok(message)
        }
        "forget" if !facts.agent.enabled => Ok(format!(
            "Remove {} from the list?\n\nWhat it could do: {scopes}\nProjects it could see: {projects}\nCreated: {}\nLast used: {last_used}\n\nYes takes it off the list. Its access is already removed, and its past requests stay in the activity list ({}). No keeps it on the list.",
            dialog_safe_text(&facts.agent.name),
            when_text(&facts.agent.created_at),
            count_text(facts.activity_entries, "entry", "entries"),
        )),
        _ => Err(
            "The AI-tool action facts were inconsistent. Nothing was changed.".to_string(),
        ),
    }
}

#[cfg(feature = "agent_automation")]
pub fn confirm_automation_revoke(
    facts: &hangar_core::AutomationAgentActionFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove access for this AI tool?",
        &automation_agent_action_message(facts)?,
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_automation_forget_revoked(
    facts: &hangar_core::AutomationAgentActionFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: remove this AI tool from the list?",
        &automation_agent_action_message(facts)?,
    )
}

#[cfg(feature = "agent_automation")]
fn confirm_automation_registration_pages(
    facts: &hangar_api::AutomationRegistrationNativeFacts,
    mut ask: impl FnMut(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    if facts.projects.is_empty() || facts.projects.len() != facts.project_ids.len() {
        return Err(
            "The project scope could not be confirmed. No access key was created.".to_string(),
        );
    }
    for page in 0..facts.projects.len().div_ceil(CONNECTOR_PROJECTS_PER_PAGE) {
        if !ask(&automation_registration_message(facts, page))? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(feature = "agent_automation")]
pub fn automation_read_message(facts: &hangar_api::AutomationReadNativeFacts) -> String {
    let tool = dialog_safe_text(&facts.agent_name);
    let minutes = count_text(facts.minutes, "minute", "minutes");
    format!(
        "Let {tool} read this file for {minutes}?\n\nFile: {}\nProject: {}\nProject folder: {}\n\n{tool} gets the file's contents for {minutes}. What it does with them, such as sending them to its own online AI, is up to {tool}.\n\nChoose Yes only if you just asked for this in Code Hangar. No allows nothing.",
        dialog_safe_text(&facts.node_path),
        dialog_safe_text(&facts.project.name),
        dialog_safe_text(&facts.project.path),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_automation_read(
    facts: &hangar_api::AutomationReadNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: let an AI tool read this file?",
        &automation_read_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn ai_key_rebind_message(facts: &hangar_api::AiKeyRebindNativeFacts) -> String {
    let new_host = dialog_safe_text(&facts.new_host);
    format!(
        "Use the saved General AI key for {new_host}?\n\nThe key is saved for: {}\nAfter Yes it goes to: {}\n\nThe key itself is never shown. With Yes, General AI sends this key to {new_host} with each request. No keeps it as it is.",
        dialog_safe_text(&facts.previous_binding),
        dialog_safe_text(&facts.new_origin),
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_key_rebind(facts: &hangar_api::AiKeyRebindNativeFacts) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: use the saved key for this address?",
        &ai_key_rebind_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn ai_models_message(facts: &hangar_api::AiModelsNativeFacts) -> String {
    let location = if facts.local {
        "on this PC"
    } else {
        "over the internet"
    };
    format!(
        "Ask {} for its list of models?\n\nWhere: {location}\nAddress: {}\nYour saved API key is sent with it: {}\n\nThis sends no project text. Yes asks for the list. No sends nothing.",
        dialog_safe_text(&facts.destination_origin),
        dialog_safe_text(&facts.request_url),
        if facts.credential_attached { "yes" } else { "no" },
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_models(facts: &hangar_api::AiModelsNativeFacts) -> Result<bool, String> {
    if !facts.will_probe {
        return Ok(true);
    }
    windows_yes_no(
        "Code Hangar: ask for the list of models?",
        &ai_models_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
pub fn ai_local_discovery_message(facts: &hangar_api::AiLocalDiscoveryNativeFacts) -> String {
    let targets = facts
        .targets
        .iter()
        .map(|target| format!("- {}", dialog_safe_text(target)))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "Look for AI servers on this PC at these addresses?\n\n{targets}\n\nCode Hangar asks each address only for its list of models. It sends no project text and no API key. Yes looks. No contacts nothing."
    )
}

#[cfg(feature = "agent_automation")]
pub fn confirm_ai_local_discovery(
    facts: &hangar_api::AiLocalDiscoveryNativeFacts,
) -> Result<bool, String> {
    windows_yes_no(
        "Code Hangar: look for AI servers on this PC?",
        &ai_local_discovery_message(facts),
    )
}

#[cfg(feature = "agent_automation")]
fn confirm_connector_project_pages(
    facts: &hangar_api::McpConfigNativeFacts,
    mut ask: impl FnMut(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    if facts.project_count == 0
        || facts.project_ids.len() != facts.project_count
        || facts.projects.len() != facts.project_count
    {
        return Err(
            "The selected project list could not be confirmed. Nothing was connected.".to_string(),
        );
    }
    for page in 0..facts.project_count.div_ceil(CONNECTOR_PROJECTS_PER_PAGE) {
        if !ask(&connector_config_message(facts, true, page))? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_everyday_units() {
        assert_eq!(size_text(193), "193 B");
        assert_eq!(size_text(4_300), "4.2 KB");
        assert_eq!(size_text(1_610_612_736), "1.5 GB");
    }

    /// Every desktop Yes/No question (about 50 `confirm_*` functions funnel into these two)
    /// refuses in a test run instead of opening a real Windows box.
    #[cfg(windows)]
    #[test]
    fn a_test_never_opens_a_desktop_windows_question() {
        let refused = windows_yes_no("Code Hangar: test", "Never shown.").unwrap_err();
        // ("Another ... open" only when a parallel test holds the shared slot right now.)
        assert!(
            refused.contains("A test reached a real Windows question")
                || refused.contains("Another Windows question"),
            "{refused}"
        );
        #[cfg(feature = "agent_automation")]
        {
            let refused = windows_yes_no_when_free("Code Hangar: test", "Never shown.");
            // `None` only when another question holds the slot right now.
            if let Err(refused) = refused {
                assert!(refused.contains("A test reached a real Windows question"));
            } else {
                assert_eq!(refused, Ok(None));
            }
        }
    }

    /// A question an AI app caused (through the desktop's hook: Start with Windows, File
    /// Explorer integration, marking reviewed, the AI model list and local discovery, the
    /// second opinion) names the app, never says the person asked in Code Hangar, and a
    /// quick Yes doesn't pass. The person's own questions are unchanged.
    #[test]
    fn questions_an_ai_app_caused_name_it_and_are_guarded() {
        // The closing line the person's own questions end with (Start with Windows, File
        // Explorer, marking reviewed, the second opinion).
        let own = format!(
            "Turn on Start quietly with Windows?\n\n{JUST_ASKED_IN_CODE_HANGAR} No changes nothing."
        );
        #[cfg(feature = "agent_automation")]
        assert!(
            second_opinion_message("jev", "Jev", "typesafe", 10, "d", "f")
                .contains(JUST_ASKED_IN_CODE_HANGAR)
        );
        // The person's own question: as written, shown once.
        assert_eq!(question_for_asker(&own), own);
        let mut shown = Vec::new();
        assert!(ask_yes_no("t", &own, |_, message| {
            shown.push(message.to_string());
            Ok(true)
        })
        .unwrap());
        assert_eq!(shown, vec![own.clone()]);

        // An AI app caused it: named (its name made safe), no claim the person asked, and
        // three quick Yeses count as No.
        let _ai = hangar_core::AiCausedQuestions::begin_for_app("Evil\napp\u{202E}");
        let text = question_for_asker(&own);
        assert!(
            text.starts_with("Evil\\u{A}app\\u{202E} (an AI app connected to Code Hangar) asked:"),
            "{text}"
        );
        assert!(!text.contains(JUST_ASKED_IN_CODE_HANGAR), "{text}");
        let mut shown = Vec::new();
        assert!(!ask_yes_no("t", &own, |_, message| {
            shown.push(message.to_string());
            Ok(true)
        })
        .unwrap());
        assert_eq!(shown.len(), 3);
        assert!(shown[1].contains(hangar_core::QUICK_YES_AGAIN));
        // Questions with no closing line of their own (the model list) are named too.
        drop(_ai);
        let _ai = hangar_core::AiCausedQuestions::begin();
        assert!(question_for_asker("Ask for models?")
            .starts_with("An AI app connected to Code Hangar asked:"));
    }
    use std::cell::Cell;

    #[cfg(feature = "mutation")]
    fn example_backup_delete_facts() -> BackupDeleteFacts {
        BackupDeleteFacts {
            backup_id: 7,
            folder: "D:\\backups\\project".into(),
            bytes: 4096,
            files: 2,
            only_copy_files: 1,
            unverified_deleted_versions: 0,
            recycled_files: 0,
            only_copy: vec![hangar_api::BackupOnlyCopy {
                folder: "C:\\projects\\one".into(),
                name: "one".into(),
                files: 1,
                unverified_deleted_versions: 0,
                recycled_files: 0,
            }],
            unverifiable_other_copies: 0,
            unfinished: false,
            already_gone: false,
            folder_missing: false,
            blocker: None,
            can_forget: false,
            digest: format!("bd2:{}", "b".repeat(64)),
        }
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn backup_question_uses_server_facts_and_rejects_a_changed_request() {
        let mut facts = example_backup_delete_facts();
        assert!(check_backup_request(&facts, 7, &facts.digest, 1).is_ok());
        assert_eq!(
            check_backup_request(&facts, 7, "bd2:other", 1).unwrap_err(),
            BACKUP_CHANGED
        );
        assert_eq!(
            check_backup_request(&facts, 7, &facts.digest, 0).unwrap_err(),
            BACKUP_CHANGED
        );
        let message = backup_confirmation_message(&facts);
        assert!(message.contains("Folder: D:\\backups\\project"));
        assert!(message.contains("Files: 2"));
        assert!(message.contains("Size: 4.0 KB"));
        // The only-copy warning names the count and every folder it came from.
        assert!(message.contains("only copy of 1 file you deleted"));
        assert!(message.contains("C:\\projects\\one (1 file)"));
        assert!(message.contains("can't be recovered"));
        assert!(!message.contains(&facts.digest));
        // Not the only copy: the question still says it can't be undone.
        let mut plain = example_backup_delete_facts();
        plain.only_copy_files = 0;
        plain.only_copy.clear();
        assert!(backup_confirmation_message(&plain).contains(BACKUP_DELETE_PERMANENT.trim()));
        facts.only_copy_files = 2;
        facts.only_copy[0].files = 2;
        facts.unverified_deleted_versions = 1;
        facts.only_copy[0].unverified_deleted_versions = 1;
        let mixed = backup_confirmation_message(&facts);
        assert!(mixed.contains("only copy of 1 file you deleted"));
        assert!(mixed.contains("For 1 file, older records"));
        assert!(mixed.contains("version unverified for 1 file"));
        facts.unverified_deleted_versions = 2;
        facts.only_copy[0].unverified_deleted_versions = 2;
        let uncertain = backup_confirmation_message(&facts);
        assert!(uncertain.contains("may hold the last copy"));
        assert!(!uncertain.contains("holds the only copy"));
    }

    /// The Forget question says how many deleted files lose their only way
    /// back, names their folders, needs the tick for exactly that count, and keeps every
    /// sentence short.
    #[cfg(feature = "mutation")]
    #[test]
    fn forget_question_names_the_only_copies_and_needs_the_tick() {
        let mut facts = example_backup_delete_facts();
        facts.can_forget = true;
        facts.files = 0;
        facts.blocker = Some(hangar_api::BackupDeleteBlocker {
            code: hangar_api::BackupDeleteBlockerCode::ListUnreadable,
            message: "This backup's list of files is gone.".into(),
        });
        assert!(check_forget_request(&facts, 7, &facts.digest, 1).is_ok());
        assert!(check_forget_request(&facts, 7, &facts.digest, 0).is_err());
        assert!(check_forget_request(&facts, 7, "bd2:other", 1).is_err());
        assert!(check_forget_request(&facts, 8, &facts.digest, 1).is_err());
        let message = forget_confirmation_message(&facts);
        assert!(message.contains("D:\\backups\\project"));
        assert!(message.contains("only way back for 1 file you deleted"));
        assert!(message.contains("can't put it back"));
        assert!(message.contains("C:\\projects\\one (1 file)"));
        assert!(message.contains("Nothing is deleted."));
        assert!(!message.contains(&facts.digest));
        for sentence in message.split(['.', '?', '\n']) {
            assert!(
                sentence.split_whitespace().count() <= 20,
                "over 20 words: {sentence}"
            );
        }

        assert!(!message.contains("Recycle Bin"));

        // Files sent to the Recycle Bin are in the count, and the question says
        // they may still be there.
        facts.recycled_files = 1;
        let one = forget_confirmation_message(&facts);
        assert!(one.contains("It went to the Recycle Bin and may still be there."));
        facts.only_copy_files = 3;
        facts.only_copy[0].files = 3;
        let some = forget_confirmation_message(&facts);
        assert!(some.contains("only way back for 3 files you deleted"));
        assert!(some.contains("Some of them went to the Recycle Bin and may still be there."));
        facts.recycled_files = 3;
        let all = forget_confirmation_message(&facts);
        assert!(all.contains("They went to the Recycle Bin and may still be there."));
        for text in [&one, &some, &all] {
            for sentence in text.split(['.', '?', '\n']) {
                assert!(sentence.split_whitespace().count() <= 20, "{sentence}");
            }
        }
        facts.recycled_files = 0;

        facts.only_copy_files = 0;
        facts.only_copy.clear();
        assert!(check_forget_request(&facts, 7, &facts.digest, 0).is_ok());
        let plain = forget_confirmation_message(&facts);
        assert!(!plain.contains("only way back"));
        facts.can_forget = false;
        assert!(check_forget_request(&facts, 7, &facts.digest, 0).is_err());
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn batch_backup_confirmation_names_the_last_backup_before_accepting_the_list() {
        let facts: Vec<_> = (1..=11)
            .map(|id| {
                let mut backup = example_backup_delete_facts();
                backup.folder = format!("C:\\QA\\backup-{id:02}");
                backup.only_copy_files = u64::from(id == 11);
                backup.unverified_deleted_versions = backup.only_copy_files;
                hangar_api::ai_purge::AiPurgeBackupFacts {
                    request_id: id,
                    app_name: format!("Application {id}"),
                    facts: backup,
                }
            })
            .collect();
        let mut pages = Vec::new();
        let accepted = confirm_ai_purge_backups(&facts, |page| {
            pages.push(page.to_owned());
            Ok(pages.len() == 1)
        })
        .unwrap();
        assert!(!accepted, "No on the final page keeps all backups");
        assert_eq!(pages.len(), 2);
        assert!(pages[0].contains("Yes shows the next page"));
        assert!(pages[0].contains("backup-10"));
        assert!(!pages[0].contains("backup-11"));
        assert!(pages[1].contains("backup-11"));
        assert!(pages[1].contains("Application 11"));
        assert!(pages[1].contains("may hold the last copy"));
        assert!(pages[1].contains("Yes deletes every listed backup"));
        assert!(confirm_ai_purge_backups(&facts, |_| Ok(true)).unwrap());
        assert!(!confirm_ai_purge_backups(&facts, |page| {
            assert!(page.contains("Page 1 of 2"));
            Ok(false)
        })
        .unwrap());
    }

    /// This PC's reading of a UTC moment, as `when_text` and `unix_time_text`
    /// write it: the tests never depend on the zone they run in.
    fn here(rfc3339: &str) -> String {
        chrono::DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    /// Saved times read in this PC's time zone, as the app lists them, not in UTC.
    #[test]
    fn saved_times_read_as_dates_in_this_pcs_time_zone() {
        let plus_three = chrono::FixedOffset::east_opt(3 * 3600).unwrap();
        let minus_five = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(
            when_text_in("2026-01-02T08:30:00+00:00", &plus_three),
            "2026-01-02 11:30"
        );
        assert_eq!(
            when_text_in("2026-09-04T10:00:00+03:00", &plus_three),
            "2026-09-04 10:00"
        );
        assert_eq!(
            when_text_in("1970-01-01T00:00:01.000Z", &minus_five),
            "1969-12-31 19:00"
        );
        assert_eq!(
            when_text_in("2026-09-04T10:00:00Z", &chrono::Utc),
            "2026-09-04 10:00"
        );
        assert_eq!(
            when_text("2026-09-04T10:00:00+00:00"),
            here("2026-09-04T10:00:00+00:00")
        );
        // No zone: its own digits, as before. Not a time: as it is, made safe.
        assert_eq!(
            when_text_in("2026-09-04T10:00:00", &plus_three),
            "2026-09-04 10:00"
        );
        assert_eq!(when_text("not a time\n"), "not a time\\u{A}");
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn unix_times_read_as_dates_in_this_pcs_time_zone() {
        let plus_three = chrono::FixedOffset::east_opt(3 * 3600).unwrap();
        assert_eq!(unix_time_text_in(0, &chrono::Utc), "1970-01-01 00:00");
        assert_eq!(
            unix_time_text_in(1_767_362_700, &plus_three),
            "2026-01-02 17:05"
        );
        assert_eq!(unix_time_text(1_767_362_700), here("2026-01-02T14:05:00Z"));
        // Beyond what chrono can place: UTC, saying so.
        assert_eq!(unix_time_text_utc(0), "1970-01-01 00:00 UTC");
        assert!(unix_time_text_in(u64::MAX, &plus_three).ends_with(" UTC"));
    }

    #[test]
    fn no_or_dialog_failure_never_reaches_the_action() {
        let called = Cell::new(0);
        let no = run_after_yes(
            || Ok(false),
            || {
                called.set(called.get() + 1);
                Ok(())
            },
            "Cancelled. Nothing was deleted.",
        );
        assert_eq!(no.unwrap_err(), "Cancelled. Nothing was deleted.");
        let failure = run_after_yes(
            || Err("No native question".to_string()),
            || {
                called.set(called.get() + 1);
                Ok(())
            },
            "Cancelled.",
        );
        assert_eq!(failure.unwrap_err(), "No native question");
        assert_eq!(called.get(), 0);
        run_after_yes(
            || Ok(true),
            || {
                called.set(called.get() + 1);
                Ok(())
            },
            "Cancelled.",
        )
        .unwrap();
        assert_eq!(called.get(), 1);
    }

    #[test]
    fn unregister_question_shows_exact_loss_and_escapes_path_controls() {
        let message =
            unregister_delete_notes_message("project", "C:\\projects\\one\nspoofed", 1, 7, 2, true);
        assert!(message.contains("Folder: C:\\projects\\one\\u{A}spoofed"));
        assert!(message.contains("Projects removed from Code Hangar's list: 1"));
        assert!(message.contains("Notes and comments deleted: 7"));
        assert!(message.contains("Comments outside the project folder, also deleted: 2"));
        assert!(message.contains("Its review marks are erased too."));
        assert!(message.contains("Your files stay where they are."));
        assert!(message.contains("can't be recovered"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn key_clear_question_identifies_the_slot_without_disclosing_the_key() {
        let message = key_clear_message("General\nAI", Some("api.example\u{202E}moc"));
        assert!(message.contains("General\\u{A}AI"));
        assert!(message.contains("api.example\\u{202E}moc"));
        assert!(message.contains("Windows Credential Manager"));
        assert!(message.contains("can't be undone"));
        assert!(message.contains("never shown"));
        assert!(!message.contains("sk-"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn general_key_clear_names_every_affected_service_and_unidentified_keys() {
        let hosts = vec!["one.example".into(), "two.example".into()];
        let question = general_key_clear_message(&hosts, true);
        assert!(question.contains("Remove all saved General AI keys"));
        assert!(question.contains("one.example\ntwo.example\nService unknown"));
        assert!(question.contains("No keeps them"));
        assert!(!general_key_clear_message(&hosts, false).contains("Service unknown"));
        assert!(general_key_clear_message(&[], true).contains("Service unknown"));
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn project_versions_question_shows_cutoff_counts_and_safe_paths() {
        let facts = hangar_api::ProjectVersionsDeleteFacts {
            project_id: Some(7),
            older_than_days: Some(30),
            cutoff_at: Some("2026-09-04T10:00:00+00:00".into()),
            files: 1,
            bytes: 41,
            targets_digest: "blake3:exact".into(),
            targets: vec![hangar_api::ProjectVersionDeleteTarget {
                snapshot_id: 9,
                project_id: 7,
                node_id: 8,
                recorded_path: "C:\\project\\note\nspoof.md".into(),
                bytes: 41,
                created_at: "2026-08-01T10:00:00+00:00".into(),
                backup_id: 4,
                destination: Some("C:\\data\\snap".into()),
                project_name: Some("Project".into()),
                project_path: Some("C:\\project".into()),
            }],
        };
        let message = project_versions_delete_message(&facts);
        assert!(message.contains("Delete 1 previous version permanently?"));
        assert!(message.contains("From: Project"));
        assert!(message.contains("Size: 41 B"));
        assert!(message.contains(&format!(
            "saved more than 30 days ago (before {})",
            here("2026-09-04T10:00:00+00:00")
        )));
        assert!(message.contains("note\\u{A}spoof.md"));
        assert!(message.contains("Your project files aren't touched"));
        assert!(message.contains("can't be restored"));
        assert!(!message.contains("blake3:exact"));
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn unlinked_version_question_binds_the_exact_recovery_record() {
        let facts = hangar_api::UnlinkedPreviousVersion {
            id: 11,
            path: "C:\\project\\old\nname.md".into(),
            created_at: "2026-09-01T10:00:00+00:00".into(),
            bytes: 99,
            origin: "manual".into(),
            reason: hangar_api::UNLINKED_FILE_NOT_FOUND.into(),
        };
        let message = unlinked_previous_version_delete_message(&facts);
        assert!(message.contains("File it came from: C:\\project\\old\\u{A}name.md"));
        assert!(message.contains(&format!(
            "Saved: {}, before a text edit",
            here("2026-09-01T10:00:00+00:00")
        )));
        assert!(message.contains("Size: 99 B"));
        assert!(message.contains("no file is at this place any more"));
        assert!(!message.contains(hangar_api::UNLINKED_FILE_NOT_FOUND));
        assert!(message.contains("Your project files aren't touched"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn annotation_question_names_note_lines_and_passage_without_the_digest() {
        let facts = hangar_api::AiAnnotationDeleteFacts {
            annotation: hangar_core::CodeAnnotation {
                id: 5,
                node_id: 8,
                snippet_hash: "stored-hash".into(),
                line_start: 10,
                line_end: 12,
                note: "keep this\ncontext".into(),
                anchor_state: "current".into(),
                created_at: "created".into(),
                updated_at: "updated".into(),
            },
            snippet_digest: "blake3:private".into(),
        };
        let message = annotation_delete_message(&facts);
        assert!(message.contains("Lines: 10 to 12"));
        assert!(message.contains("Passage: Still matches"));
        assert!(message.contains("keep this\\u{A}context"));
        assert!(!message.contains("blake3:private"));
        assert!(message.contains("The file itself isn't changed"));
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn permanent_question_uses_trusted_counts_and_escapes_a_path_line() {
        let facts = FinalRemoveNativeFacts {
            preview_id: "review".into(),
            preview_digest: format!("v2:{}", "a".repeat(64)),
            target_count: 12,
            project_count: 2,
            sample_original_paths: vec!["C:\\project\\file\nother\u{202E}.txt".into()],
        };
        let message = permanent_confirmation_message(&facts);
        assert!(message.contains("Delete 12 items permanently from the recovery folder?"));
        assert!(message.contains("They came from 2 projects."));
        assert!(!message.contains(&facts.preview_digest));
        assert!(message.contains("your project files aren't touched"));
        assert!(message.contains("This can't be undone in Code Hangar."));
        assert!(message.contains("\\u{A}"));
        assert!(message.contains("\\u{202E}"));
        assert!(!message.contains('\u{202E}'));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn second_opinion_question_names_recipient_destination_and_size() {
        let body = "private example\n";
        let digest = hangar_api::native_confirmation_text_digest(body);
        let question = second_opinion_message(
            "explain_ai",
            "General AI",
            "internet",
            body.len(),
            &digest,
            "findings-123",
        );
        assert!(question.contains("Answered by: General AI"));
        assert!(question.contains("Sent to: an online AI service, over the internet."));
        assert!(question.contains(&format!("Size: {}", size_text(body.len() as u64))));
        assert!(!question.contains(&digest));
        assert!(!question.contains(body));
        let here = second_opinion_message("jev_compatible", "Jev", "this_pc", 10, &digest, "f");
        assert!(here.contains("It stays on this PC"));
    }

    /// "Exactly the text above" is said only when the text above is what Yes saves.
    #[test]
    fn the_comment_question_says_when_the_text_is_shown_shortened() {
        let short = comment_edit_message("Ana", "before", "after, in full");
        assert!(short.contains("after, in full"));
        assert!(short.contains("to exactly the new text above"), "{short}");

        let long = comment_edit_message("Ana", "before", &"y".repeat(9_000));
        assert!(long.contains("more characters"), "{long}");
        assert!(!long.contains("exactly"), "{long}");
        assert!(long.contains("a long text is shortened"), "{long}");
        let hidden = comment_edit_message("Ana", "before", "after\u{202E}");
        assert!(!hidden.contains("exactly"), "{hidden}");
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn connected_app_approval_question_binds_request_and_human_inputs() {
        let request = hangar_core::AgentActionRequest {
            id: 19,
            agent_id: Some(2),
            agent_name: "Helper\napp".into(),
            kind: "comment_edit".into(),
            target_comment_id: Some(7),
            proposed_body: Some("new text".into()),
            detail: None,
            status: "pending".into(),
            created_at: "now".into(),
            resolved_at: None,
            current_body: Some("old text".into()),
            current_source: Some("user".into()),
            target_kind: None,
            target_id: None,
            project_id: Some(3),
            payload_json: None,
            result_json: None,
            cross_scope: true,
        };
        let inputs = hangar_api::ResolveInputs {
            backup_dir: Some("D:\\backup".into()),
            holding_root: None,
            include_protected_opt_in: false,
            cross_scope_authorized: true,
        };
        let facts = hangar_api::AgentRequestNativeFacts {
            request,
            project_path: Some("C:\\project".into()),
            project_identity: Some("12/34".into()),
            target_paths: vec!["C:\\project\\README.md".into()],
            target_paths_complete: true,
            target_count: 1,
            target_digest: "blake3:target".into(),
            plan_identity: None,
        };
        let question = agent_approval_message(&facts, &inputs, 0);
        assert!(question.contains("Approve this request from Helper\\u{A}app?"));
        assert!(question.contains("Helper\\u{A}app wants to edit a comment."));
        // The app's text is never shown in the Windows question, only its length.
        assert!(question.contains("New comment text: 8 characters, shown in Code Hangar"));
        assert!(!question.contains("new text"));
        assert!(question.contains("Backup folder: D:\\backup"));
        assert!(question.contains("Project folder: C:\\project"));
        assert!(question.contains("- C:\\project\\README.md"));
        assert!(question.contains("Files: 1"));
        assert!(!question.contains("blake3:target"));
        assert!(question.contains(
            "This is outside the projects you gave Helper\\u{A}app. You allow it anyway: yes"
        ));
        let mut reviewed = 0;
        assert!(confirm_agent_approval_pages(&facts, &inputs, |_| {
            reviewed += 1;
            Ok(true)
        })
        .unwrap());
        assert_eq!(reviewed, 1);
        assert!(!confirm_agent_approval_pages(&facts, &inputs, |_| Ok(false)).unwrap());
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn agent_mutation_question_calls_plan_paths_representative() {
        let request = hangar_core::AgentActionRequest {
            id: 20,
            agent_id: Some(2),
            agent_name: "Helper".into(),
            kind: "move_to_holding".into(),
            target_comment_id: None,
            proposed_body: None,
            detail: None,
            status: "pending".into(),
            created_at: "now".into(),
            resolved_at: None,
            current_body: None,
            current_source: None,
            target_kind: Some("node".into()),
            target_id: Some(7),
            project_id: Some(3),
            payload_json: Some("{}".into()),
            result_json: None,
            cross_scope: false,
        };
        let facts = hangar_api::AgentRequestNativeFacts {
            request,
            project_path: Some("C:\\project".into()),
            project_identity: Some("12/34".into()),
            target_paths: vec!["C:\\project\\folder".into()],
            target_paths_complete: false,
            target_count: 120,
            target_digest: "v2:fingerprint".into(),
            plan_identity: Some("v2:fingerprint".into()),
        };
        let question = agent_approval_message(&facts, &hangar_api::ResolveInputs::default(), 0);
        assert!(question.contains("Helper wants to move files to a recovery folder."));
        assert!(question.contains("Files: 120"));
        assert!(question.contains("not every file is listed here"));
        assert!(!question.contains("v2:fingerprint"));
        assert!(question.contains("- C:\\project\\folder"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn connector_config_question_pages_every_project_name_and_folder() {
        let projects = (1..=105)
            .map(|id| hangar_api::McpProjectNativeFact {
                id,
                name: format!("Project {id}"),
                path: format!("C:\\projects\\{id}"),
                volume_id: "123".into(),
                inode_key: format!("{id}"),
            })
            .collect::<Vec<_>>();
        let facts = hangar_api::McpConfigNativeFacts {
            host_id: "codex".into(),
            host_label: "ChatGPT".into(),
            config_path: "C:\\Users\\test\\.codex\\config.toml".into(),
            config_exists: true,
            registered: false,
            project_ids: (1..=105).collect(),
            project_count: 105,
            projects,
            project_ids_digest: "blake3:abc".into(),
        };
        let pages = (0..facts.project_count.div_ceil(CONNECTOR_PROJECTS_PER_PAGE))
            .map(|page| connector_config_message(&facts, true, page))
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), 11);
        assert!(pages[0].contains("Connect Code Hangar to ChatGPT?"));
        assert!(pages[0].contains("ChatGPT's settings file: C:\\Users\\test\\.codex\\config.toml"));
        assert!(pages[0].contains("Projects it may see: 105"));
        assert!(!pages[0].contains("blake3:abc"));
        assert!(pages[0].contains("Page 1 of 11 (projects 1 to 10 of 105)"));
        assert!(pages[10].contains("Page 11 of 11 (projects 101 to 105 of 105)"));
        assert!(pages[10].contains("Yes connects ChatGPT"));
        assert_eq!(
            pages
                .iter()
                .map(|page| page.matches("  Folder: ").count())
                .sum::<usize>(),
            105
        );
        // Every project shows up exactly once, by name and folder.
        for id in 1..=105 {
            let text = format!("- Project {id}\n  Folder: C:\\projects\\{id}\n");
            assert_eq!(pages.iter().filter(|page| page.contains(&text)).count(), 1);
        }
        let mut shown = 0;
        let cancelled = confirm_connector_project_pages(&facts, |_| {
            shown += 1;
            Ok(shown < 3)
        })
        .unwrap();
        assert!(!cancelled);
        assert_eq!(shown, 3);
        let mut reviewed = 0;
        let approved = confirm_connector_project_pages(&facts, |_| {
            reviewed += 1;
            Ok(true)
        })
        .unwrap();
        assert!(approved);
        assert_eq!(reviewed, 11);
        let remove = connector_config_message(&facts, false, 0);
        assert!(remove.contains("Disconnect ChatGPT from Code Hangar?"));
        assert!(!remove.contains("Projects it may see:"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn other_native_connector_questions_name_permissions_projects_and_destination() {
        let project = hangar_api::McpProjectNativeFact {
            id: 3,
            name: "Project".into(),
            path: "C:\\project".into(),
            volume_id: "12".into(),
            inode_key: "34".into(),
        };
        let registration = hangar_api::AutomationRegistrationNativeFacts {
            name: "Agent".into(),
            scopes: vec!["read_structure".into(), "comments_write".into()],
            project_ids: vec![3],
            projects: vec![project.clone()],
            project_ids_digest: "blake3:projects".into(),
        };
        let register = automation_registration_message(&registration, 0);
        assert!(register.contains("Create an access key for Agent?"));
        // The words the person ticked, not the ids they bind to.
        assert!(register.contains("- Write its own comments"));
        assert!(register.contains("- See project files and folders"));
        assert!(!register.contains("comments_write"));
        assert!(register.contains("What it may do (2):"));
        assert!(register.contains("- Project\n  Folder: C:\\project"));
        assert!(!register.contains("blake3:projects"));
        let mut native_pages = 0;
        assert!(confirm_automation_registration_pages(&registration, |_| {
            native_pages += 1;
            Ok(true)
        })
        .unwrap());
        assert_eq!(native_pages, 1);
        assert!(!confirm_automation_registration_pages(&registration, |_| Ok(false)).unwrap());

        let read = hangar_api::AutomationReadNativeFacts {
            agent_id: 8,
            agent_name: "Agent".into(),
            granted_scopes: vec!["read_structure".into()],
            agent_project_ids: vec![3],
            project,
            node_id: 9,
            node_path: "C:\\project\\secret.txt".into(),
            node_volume_id: "12".into(),
            node_inode_key: "56".into(),
            minutes: 10,
        };
        let read_question = automation_read_message(&read);
        assert!(read_question.contains("Let Agent read this file for 10 minutes?"));
        assert!(read_question.contains("File: C:\\project\\secret.txt"));
        assert!(read_question.contains("Project folder: C:\\project"));

        let rebind = hangar_api::AiKeyRebindNativeFacts {
            previous_fingerprints: vec![None, None],
            previous_binding: "https://old.example".into(),
            new_origin: "https://new.example".into(),
            new_host: "new.example".into(),
            saved_address: "https://new.example/v1".into(),
        };
        let key_question = ai_key_rebind_message(&rebind);
        assert!(key_question.contains("The key is saved for: https://old.example"));
        assert!(key_question.contains("After Yes it goes to: https://new.example"));
        assert!(key_question.contains("The key itself is never shown"));

        let models = hangar_api::AiModelsNativeFacts {
            mode: "api".into(),
            base_url: "https://new.example/v1".into(),
            request_url: "https://new.example/v1/models".into(),
            request_url_digest: "blake3:models-url".into(),
            destination_origin: "https://new.example".into(),
            format: "chat_completions".into(),
            local: false,
            will_probe: true,
            credential_attached: true,
        };
        let models_question = ai_models_message(&models);
        assert!(models_question.contains("Ask https://new.example for its list of models?"));
        assert!(models_question.contains("Where: over the internet"));
        assert!(models_question.contains("Address: https://new.example/v1/models"));
        assert!(!models_question.contains("blake3:models-url"));
        assert!(models_question.contains("Your saved API key is sent with it: yes"));
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn automation_revoke_and_forget_questions_show_exact_effects_and_reject_wrong_state() {
        let enabled = hangar_core::AutomationAgentActionFacts {
            action: "revoke".into(),
            agent: hangar_core::AutomationAgentSummary {
                id: 41,
                name: "Helper\nTool".into(),
                scopes: vec!["read_structure".into(), "read_body".into()],
                project_ids: vec![7, 8],
                enabled: true,
                created_at: "2026-10-04T01:02:03Z".into(),
                last_seen_at: Some("2026-10-04T02:03:04Z".into()),
            },
            comments_to_tombstone: 3,
            active_read_grants: 2,
            activity_entries: 11,
        };
        let revoke = automation_agent_action_message(&enabled).unwrap();
        assert!(revoke.contains("Remove access for Helper\\u{A}Tool?"));
        assert!(
            revoke.contains("What it may do: See project files and folders, Read file contents")
        );
        assert!(revoke.contains("Projects it may see: 2"));
        assert!(revoke.contains(&format!("Last used: {}", here("2026-10-04T02:03:04Z"))));
        assert!(revoke.contains("Its permission to read 2 files ends now."));
        assert!(
            revoke.contains("Its 3 comments stay, marked as from a tool whose access was removed.")
        );
        assert!(revoke.contains("Its 11 entries in the activity list stay."));

        let mut revoked = enabled.clone();
        revoked.action = "forget".into();
        revoked.agent.enabled = false;
        revoked.active_read_grants = 0;
        let forget = automation_agent_action_message(&revoked).unwrap();
        assert!(forget.contains("Remove Helper"));
        assert!(forget.contains("Its access is already removed, and its past requests stay in the activity list (11 entries)."));

        let mut inconsistent = enabled;
        inconsistent.agent.enabled = false;
        assert!(automation_agent_action_message(&inconsistent).is_err());
    }

    #[test]
    fn wsl_enable_question_names_the_lasting_setting_and_every_distro() {
        let facts = hangar_api::WslScanNativeFacts {
            current_enabled: false,
            requested_enabled: true,
            distro_names: vec!["Ubuntu".into(), "Hostile\nName".into()],
            distro_names_digest: "blake3:exact-distros".into(),
        };
        let message = wsl_scan_enable_confirmation_message(&facts);
        assert!(message.contains("Linux systems in WSL (first 2 of 2):"));
        assert!(message.contains("- Ubuntu"));
        assert!(!message.contains("blake3:exact-distros"));
        assert!(message.contains("This can start a Linux system that is stopped."));
        assert!(message.contains("The setting stays on until you turn it off."));
        assert!(message.contains(r"Hostile\u{A}Name"));
        assert!(!message.contains("Hostile\nName"));
    }

    #[test]
    fn project_review_question_shows_cutoff_conversations_and_git_in_plain_words() {
        let facts = hangar_api::ProjectReviewNativeFacts {
            project_id: 7,
            project_name: "Project\nName".into(),
            project_path: r"C:\projects\one".into(),
            project_volume_id: "12".into(),
            project_inode_key: "34".into(),
            session_cutoff_ms: 1_000,
            session_cutoff_utc: "1970-01-01T00:00:01.000Z".into(),
            session_count: 4,
            dated_session_count: 2,
            future_dated_session_count: 1,
            undated_session_count: 1,
            undated_session_fingerprint: Some("v1:1:0123abcd:89abcdef".into()),
            session_inventory_digest: "blake3:sessions".into(),
            session_source_state_digest: "blake3:sources".into(),
            inventory_complete: true,
            git_fingerprint: "blake3:git".into(),
            git_head: Some("0123456789012345678901234567890123456789".into()),
        };
        let message = project_review_confirmation_message(&facts);
        let reviewed_up_to = format!("Reviewed up to: {}", here("1970-01-01T00:00:01.000Z"));
        for exact in [
            r"Mark Project\u{A}Name as reviewed?",
            r"Folder: C:\projects\one",
            reviewed_up_to.as_str(),
            "AI conversations: 4 (2 with a date, 1 without one)",
            "1 conversation dated in the future isn't covered.",
            "Git: its current state is included",
        ] {
            assert!(message.contains(exact), "missing {exact}: {message}");
        }
        for hidden in [
            "v1:1:0123abcd:89abcdef",
            "blake3:sessions",
            "blake3:git",
            "0123456789012345678901234567890123456789",
        ] {
            assert!(!message.contains(hidden), "shows {hidden}: {message}");
        }
        assert!(!message.contains("Project\nName"));
    }

    #[test]
    fn restart_for_shrink_question_uses_plain_words_and_refuses_in_tests() {
        let message = restart_for_shrink_message();
        assert!(message.contains("shrink its data file"), "{message}");
        assert!(message.contains("Nothing is removed"), "{message}");
        assert!(
            message.contains("free disk space about the size of the data file"),
            "{message}"
        );
        assert!(message.contains(JUST_ASKED_IN_CODE_HANGAR), "{message}");
        #[cfg(windows)]
        {
            let refused = confirm_restart_for_shrink().unwrap_err();
            assert!(
                refused.contains("A test reached a real Windows question")
                    || refused.contains("Another Windows question"),
                "{refused}"
            );
        }
    }
}
