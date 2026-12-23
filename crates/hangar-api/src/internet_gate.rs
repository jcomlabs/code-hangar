//! The first time Code Hangar would go online, it asks.
//!
//! Windows doesn't ask about outgoing connections, so Code Hangar does: before the
//! first request to anything that isn't on this PC (an online AI service, or starting
//! Codex, which talks to its own service), a Windows question says "From now on, Code
//! Hangar will connect to the internet when you ask it to." Yes is remembered; No sends
//! nothing. Settings can take the Yes back, and then the next request asks again.
//! `hangar_ai::internet_allowed` is the only door every request goes through; this
//! module is the gate the desktop installs on it.

use std::sync::Mutex;

use crate::{to_message, AppState};

pub const FIRST_INTERNET_USE_TITLE: &str = "Code Hangar: connect to the internet?";

/// What the person reads. Kept in one place so the Settings page and the question agree.
pub fn first_internet_use_message() -> &'static str {
    "From now on, Code Hangar will connect to the internet when you ask it to.\n\nWindows doesn't ask about outgoing connections, so this is the moment you decide.\n\nYes allows it from now on; you can take it back in Settings > System. No keeps Code Hangar off the internet, and nothing is sent."
}

/// One question at a time: a second request waits for the first answer instead of
/// asking again.
static ASKING: Mutex<()> = Mutex::new(());

/// The gate: Ok when the person already allowed it, or says Yes now.
pub fn internet_gate(state: &AppState) -> Result<(), String> {
    internet_gate_with(state, confirm_first_internet_use)
}

fn internet_gate_with(
    state: &AppState,
    ask: impl FnOnce() -> Result<bool, String>,
) -> Result<(), String> {
    let _one_question = ASKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let db = state.db()?;
    if db.internet_use_allowed_value().map_err(to_message)? {
        return Ok(());
    }
    // Letting Code Hangar online at all is the person's own decision: an AI app's request
    // never asks it.
    if hangar_core::ai_caused_questions() {
        return Err(
            "Code Hangar isn't allowed to use the internet yet. The person decides that the first time they use online AI in Code Hangar's window. Nothing was sent."
                .to_string(),
        );
    }
    if !ask()? {
        return Err(
            "You chose to keep Code Hangar off the internet. Nothing was sent.".to_string(),
        );
    }
    db.set_internet_use_allowed(true).map_err(to_message)?;
    Ok(())
}

/// Whether the person has allowed Code Hangar online (Settings shows it).
pub fn internet_use_allowed(state: &AppState) -> Result<bool, String> {
    state.db()?.internet_use_allowed_value().map_err(to_message)
}

/// Take the Yes back: the next request asks again. Turning it on happens only through
/// the Windows question, never from the page.
pub fn internet_use_revoke(state: &AppState) -> Result<bool, String> {
    let db = state.db()?;
    db.set_internet_use_allowed(false).map_err(to_message)?;
    db.internet_use_allowed_value().map_err(to_message)
}

#[cfg(windows)]
fn confirm_first_internet_use() -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire()
        .map_err(|_| "Another Windows question is open. Nothing was sent.".to_string())?;
    crate::native_question::ask_yes_no(FIRST_INTERNET_USE_TITLE, first_internet_use_message())?
        .ok_or_else(|| "Windows couldn't show the question. Nothing was sent.".to_string())
}

#[cfg(not(windows))]
fn confirm_first_internet_use() -> Result<bool, String> {
    Err("Going online needs a Windows question. Nothing was sent.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ai_app_never_triggers_the_first_internet_question() {
        let state = AppState::memory().unwrap();
        let refused = {
            let _ai_caused = hangar_core::AiCausedQuestions::begin();
            internet_gate_with(&state, || panic!("an AI app's request asked the person"))
        };
        assert!(refused
            .unwrap_err()
            .contains("isn't allowed to use the internet yet"));
        assert!(!internet_use_allowed(&state).unwrap());
        // Once the person allowed it, an AI app's request goes through.
        internet_gate_with(&state, || Ok(true)).unwrap();
        let _ai_caused = hangar_core::AiCausedQuestions::begin();
        internet_gate_with(&state, || panic!("already allowed")).unwrap();
    }

    #[test]
    fn the_first_request_asks_a_yes_is_remembered_and_can_be_taken_back() {
        let state = AppState::memory().unwrap();
        assert!(!internet_use_allowed(&state).unwrap());

        // No: nothing is sent and nothing is remembered.
        let refused = internet_gate_with(&state, || Ok(false)).unwrap_err();
        assert!(refused.ends_with("Nothing was sent."), "{refused}");
        assert!(!internet_use_allowed(&state).unwrap());

        // Yes: allowed, and the next request doesn't ask.
        internet_gate_with(&state, || Ok(true)).unwrap();
        assert!(internet_use_allowed(&state).unwrap());
        internet_gate_with(&state, || panic!("an allowed PC must not ask again")).unwrap();

        // Taken back in Settings: the next request asks again.
        assert!(!internet_use_revoke(&state).unwrap());
        let mut asked = false;
        internet_gate_with(&state, || {
            asked = true;
            Ok(true)
        })
        .unwrap();
        assert!(asked);
    }

    #[test]
    fn the_question_says_what_happens_from_now_on() {
        let message = first_internet_use_message();
        assert!(message.starts_with(
            "From now on, Code Hangar will connect to the internet when you ask it to."
        ));
        assert!(message.contains("Windows doesn't ask about outgoing connections"));
        assert!(message.contains("nothing is sent"));
    }
}
