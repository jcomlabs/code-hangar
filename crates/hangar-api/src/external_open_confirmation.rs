//! Independent Windows confirmation before handing an inventoried path to its system association.
//! A file association may execute code, even for an extension that looks like a document.

use std::path::Path;

/// The caller must revalidate the target inside `action` before invoking Explorer. A prompt
/// cannot pin a pathname against replacement while the user is reading it.
pub(crate) fn confirm_external_open_then<T, F>(path: &Path, action: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    with_external_open_confirmation(path, native_confirm_external_open, action)
}

fn with_external_open_confirmation<T, C, F>(path: &Path, confirm: C, action: F) -> Result<T, String>
where
    C: FnOnce(&Path) -> Result<bool, String>,
    F: FnOnce() -> Result<T, String>,
{
    if !confirm(path)? {
        return Err("Not opened: the Windows confirmation was declined.".into());
    }
    action()
}

#[cfg(windows)]
fn native_confirm_external_open(path: &Path) -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing opened.".to_string()
    })?;

    // DB paths are UTF-8; refusing an unrepresentable path keeps the visible identity exact.
    let display_path = path
        .to_str()
        .ok_or_else(|| "Windows can't show this path exactly. Nothing opened.".to_string())?;
    let title = "Code Hangar: open with the default app?";
    // When an AI app caused this question, the person didn't ask for it: say so.
    let closing = if hangar_core::ai_caused_questions() {
        format!("{} asked to open it. Once it's open, Code Hangar can't watch or undo what that app does. Choose Yes only if you want it opened. No opens nothing.", super::safe_export::ai_asker_label())
    } else {
        "Choose Yes only if you just asked for this in Code Hangar. No opens nothing.".to_string()
    };
    let base = format!(
        "Open this with its default app in Windows?\n\nPath: {}\n\nWindows picks the app. For some kinds of file that app runs code, which can read or change your files.\n\n{closing}",
        dialog_safe_text(display_path),
    );
    // A question an AI app caused: a quick Yes is asked again (`guarded_yes`).
    hangar_core::guarded_yes(|asked_again| {
        let text = if asked_again {
            format!("{base}\n\n{}", hangar_core::QUICK_YES_AGAIN)
        } else {
            base.clone()
        };
        crate::native_question::ask_yes_no(title, &text)?.ok_or_else(|| {
            "Windows couldn't show the external-open confirmation. Nothing opened.".to_string()
        })
    })
}

#[cfg(not(windows))]
fn native_confirm_external_open(_path: &Path) -> Result<bool, String> {
    Err("External opening requires a native confirmation on this platform. Nothing opened.".into())
}

#[cfg(all(test, windows))]
#[test]
fn native_question_slot_serializes_external_open_and_safe_export_families() {
    let held = hangar_core::NativeQuestionSlot::acquire().unwrap();
    let target = Path::new("C:\\synthetic\\item.txt");
    let external = confirm_external_open_then(target, || Ok(()));
    assert!(external.unwrap_err().contains("Another Windows question"));
    let export = super::safe_export::confirm_export(target, "fixture", 1, "fixture");
    assert!(export.unwrap_err().contains("Another Windows question"));
    drop(held);
    assert!(hangar_core::NativeQuestionSlot::acquire().is_ok());
    // With the slot free, a test run still never opens either Windows question.
    let external = confirm_external_open_then(target, || Ok(()));
    assert!(external
        .unwrap_err()
        .contains("A test reached a real Windows question"));
    let export = super::safe_export::confirm_export(target, "fixture", 1, "fixture");
    assert!(export
        .unwrap_err()
        .contains("A test reached a real Windows question"));
}

#[cfg(windows)]
fn dialog_safe_text(value: &str) -> String {
    hangar_core::question_text::question_safe_text(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn decline_never_runs_external_action() {
        let path = Path::new(r"C:\safe-fixture\script.cmd");
        let actions = Cell::new(0);
        let result: Result<(), String> = with_external_open_confirmation(
            path,
            |shown| {
                assert_eq!(shown, path);
                Ok(false)
            },
            || {
                actions.set(actions.get() + 1);
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("declined"));
        assert_eq!(actions.get(), 0);
    }

    #[test]
    fn failed_native_confirmation_never_runs_external_action() {
        let actions = Cell::new(0);
        let result: Result<(), String> = with_external_open_confirmation(
            Path::new(r"C:\safe-fixture\script.cmd"),
            |_| Err("Windows dialog failed".into()),
            || {
                actions.set(actions.get() + 1);
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("dialog failed"));
        assert_eq!(actions.get(), 0);
    }

    #[test]
    fn explicit_yes_preserves_authorized_open_action() {
        let actions = Cell::new(0);
        let result = with_external_open_confirmation(
            Path::new(r"C:\safe-fixture\script.cmd"),
            |_| Ok(true),
            || {
                actions.set(actions.get() + 1);
                Ok("authorized open")
            },
        )
        .unwrap();
        assert_eq!(result, "authorized open");
        assert_eq!(actions.get(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn unsafe_path_controls_cannot_change_dialog_lines() {
        let safe = dialog_safe_text("C:\\project\\file\nYes\u{202e}.cmd");
        assert!(!safe.contains('\n'));
        assert!(!safe.contains('\u{202e}'));
        assert!(safe.contains("\\u{A}"));
        assert!(safe.contains("\\u{202E}"));
    }

    #[cfg(windows)]
    #[test]
    fn spaces_and_unseen_characters_cannot_hide_what_kind_of_file_it_is() {
        let spaced = dialog_safe_text(&format!("C:\\project\\plan.md{}.cmd", " ".repeat(200)));
        assert_eq!(spaced, "C:\\project\\plan.md [200 spaces] .cmd");
        let unseen = dialog_safe_text("C:\\project\\plan\u{200b}.md\u{2028}.cmd");
        assert_eq!(unseen, "C:\\project\\plan\\u{200B}.md\\u{2028}.cmd");
    }
}
