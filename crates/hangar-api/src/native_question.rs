//! Every Windows question and window Code Hangar opens goes through here, so each one
//! belongs to the main window: it opens in front of Code Hangar, on the same monitor, and
//! can't end up behind it (24 Nov 2026, the owner's own defect: questions opened on another
//! monitor or behind the window). It is also the one place a test run is stopped before a
//! real Windows question appears ([`hangar_core::native_questions_forbidden`]).
//!
//! The main window's handle is the one the desktop records
//! ([`hangar_core::set_native_question_owner`]), used only while it is a live, visible, not
//! minimized window of this process. A modal question asked on the main window's thread is
//! owned by the main window; one asked on any other thread is owned by a helper window made
//! on the asking thread over the main window ([`QuestionOwner`], CV-4), so it never waits on
//! the main window's thread. Without a usable main window the box opens as before, on top
//! of every window and brought to the front. [`owner_window`] is only for windows that
//! aren't modal to their parent (Windows Settings, a Properties window, the UAC consent).

/// Whether a real Windows question or window may open in this process.
pub fn questions_forbidden() -> bool {
    cfg!(test) || hangar_core::native_questions_forbidden()
}

/// The refusal every question gives inside a test run.
pub fn test_refusal() -> String {
    hangar_core::NATIVE_QUESTION_IN_TEST.to_string()
}

/// Ask Yes/No (No is the default button). `Ok(Some(yes))`, `Ok(None)` when Windows couldn't
/// show the box (each caller says what that means in its own words), or `Err` in a test run.
/// The caller holds the shared [`hangar_core::NativeQuestionSlot`] and applies
/// `guarded_yes`; this only shows the box.
#[cfg(windows)]
pub fn ask_yes_no(title: &str, message: &str) -> Result<Option<bool>, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO,
    };
    if questions_forbidden() {
        return Err(test_refusal());
    }
    let response = show(title, message, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING);
    if response == 0 {
        return Ok(None);
    }
    Ok(Some(response == IDYES))
}

#[cfg(not(windows))]
pub fn ask_yes_no(_title: &str, _message: &str) -> Result<Option<bool>, String> {
    if questions_forbidden() {
        return Err(test_refusal());
    }
    Ok(None)
}

/// Tell the person something with an OK button. `false` when nothing was shown (a test run,
/// or Windows couldn't show it).
#[cfg(windows)]
pub fn tell(title: &str, message: &str, warning: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING, MB_OK};
    if questions_forbidden() {
        return false;
    }
    let icon = if warning {
        MB_ICONWARNING
    } else {
        MB_ICONINFORMATION
    };
    show(title, message, MB_OK | icon) != 0
}

#[cfg(not(windows))]
pub fn tell(_title: &str, _message: &str, _warning: bool) -> bool {
    false
}

/// The main window's handle to pass as owner or parent to a Windows window this thread opens
/// (the credentials window, a Properties window), or 0 when there is no usable owner (see the
/// module notes).
#[cfg(windows)]
pub fn owner_window() -> isize {
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SendMessageTimeoutW,
        SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_NULL,
    };
    let recorded = hangar_core::native_question_owner();
    if recorded == 0 {
        return 0;
    }
    let window = recorded as windows_sys::Win32::Foundation::HWND;
    // SAFETY: these only read a window's state by its handle; a stale handle reads as "no
    // window" and is never dereferenced by this process.
    unsafe {
        if IsWindow(window) == 0 || IsWindowVisible(window) == 0 || IsIconic(window) != 0 {
            return 0;
        }
        let mut process = 0u32;
        let thread = GetWindowThreadProcessId(window, &mut process);
        if thread == 0 || process != GetCurrentProcessId() {
            return 0;
        }
        if thread == GetCurrentThreadId() {
            return recorded;
        }
        let mut answer = 0usize;
        let answered = SendMessageTimeoutW(
            window,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            OWNER_ANSWER_MS,
            &mut answer,
        );
        if answered == 0 {
            return 0;
        }
    }
    recorded
}

#[cfg(not(windows))]
pub fn owner_window() -> isize {
    0
}

/// How long a question asked from another thread waits for the main window's thread to
/// answer before it opens without an owner.
#[cfg(windows)]
const OWNER_ANSWER_MS: u32 = 250;

/// The window that owns a modal question (a message box, the credentials window) asked now
/// on this thread (CV-4). On the main window's own thread it is the main window. On any
/// other thread it is a helper window made on this thread: invisible, one pixel, topmost, at
/// the centre of the main window, so the question opens over Code Hangar on its monitor.
///
/// Why this can't freeze or deadlock: a modal box disables its owner and, when the owner
/// belongs to another thread, Windows sends that thread messages and joins the two threads'
/// input; a busy main-window thread would then hold the box (or the box the thread). The
/// helper belongs to the asking thread and has no owner of its own, so every message the box
/// causes goes to the asking thread, which is running the box's own loop, and nothing is sent
/// to or waited for from the main window's thread. Reading the main window's place
/// (`GetWindowRect`) sends it no message. If the helper can't be made, the question opens
/// unowned, on top of every window and brought to the front, as it did before 7256540.
pub struct QuestionOwner {
    window: isize,
    helper: bool,
}

impl QuestionOwner {
    /// The handle to pass as owner or parent (0: unowned).
    pub fn window(&self) -> isize {
        self.window
    }
}

#[cfg(windows)]
impl Drop for QuestionOwner {
    fn drop(&mut self) {
        if self.helper && self.window != 0 {
            // SAFETY: the helper was made on this thread by `helper_owner_over` and is
            // destroyed once, here.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(
                    self.window as windows_sys::Win32::Foundation::HWND,
                );
            }
        }
    }
}

/// See [`QuestionOwner`]. Unowned (0) when the main window isn't a live, visible, not
/// minimized window of this process.
#[cfg(windows)]
pub fn question_owner() -> QuestionOwner {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    };
    let unowned = QuestionOwner {
        window: 0,
        helper: false,
    };
    let recorded = hangar_core::native_question_owner();
    if recorded == 0 {
        return unowned;
    }
    let main = recorded as windows_sys::Win32::Foundation::HWND;
    // SAFETY: these only read a window's state by its handle (no message is sent); a stale
    // handle reads as "no window".
    unsafe {
        if IsWindow(main) == 0 || IsWindowVisible(main) == 0 || IsIconic(main) != 0 {
            return unowned;
        }
        let mut process = 0u32;
        let thread = GetWindowThreadProcessId(main, &mut process);
        if thread == 0 || process != GetCurrentProcessId() {
            return unowned;
        }
        if thread == GetCurrentThreadId() {
            return QuestionOwner {
                window: recorded,
                helper: false,
            };
        }
        let mut place: RECT = std::mem::zeroed();
        if GetWindowRect(main, &mut place) == 0 {
            return unowned;
        }
        let window = helper_owner_over(&place);
        QuestionOwner {
            window,
            helper: window != 0,
        }
    }
}

#[cfg(not(windows))]
pub fn question_owner() -> QuestionOwner {
    QuestionOwner {
        window: 0,
        helper: false,
    }
}

/// An invisible one-pixel topmost window made on this thread at the centre of `place`
/// (see [`QuestionOwner`]); 0 when Windows refuses.
#[cfg(windows)]
fn helper_owner_over(place: &windows_sys::Win32::Foundation::RECT) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, SetLayeredWindowAttributes, ShowWindow, LWA_ALPHA, SW_SHOWNOACTIVATE,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    // Windows' own STATIC class: nothing to register, and it draws nothing of its own here.
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let x = place.left + (place.right - place.left) / 2;
    let y = place.top + (place.bottom - place.top) / 2;
    // SAFETY: the class name is NUL-terminated and lives for the call; the window is owned
    // by no one, made on this thread and destroyed by `QuestionOwner::drop` on this thread.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            x,
            y,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if window.is_null() {
            return 0;
        }
        SetLayeredWindowAttributes(window, 0, 0, LWA_ALPHA);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        window as isize
    }
}

#[cfg(windows)]
fn show(
    title: &str,
    message: &str,
    style: windows_sys::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE,
) -> i32 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_SETFOREGROUND, MB_TOPMOST};
    let wide = |text: &str| {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let title = wide(title);
    let message = wide(message);
    let owner = question_owner();
    // SAFETY: both texts are NUL-terminated and live for the call; the owner is 0, the main
    // window on its own thread, or a helper window of this thread (see QuestionOwner).
    unsafe {
        MessageBoxW(
            owner.window() as windows_sys::Win32::Foundation::HWND,
            message.as_ptr(),
            title.as_ptr(),
            style | MB_SETFOREGROUND | MB_TOPMOST,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_run_never_opens_a_windows_question() {
        assert!(questions_forbidden());
        let refused = ask_yes_no("Code Hangar: test", "Never shown.").unwrap_err();
        assert!(
            refused.contains("A test reached a real Windows question"),
            "{refused}"
        );
        assert!(!tell("Code Hangar: test", "Never shown.", false));
        // No window was recorded in this test process, so nothing has an owner.
        assert_eq!(owner_window(), 0);
    }

    /// CV-4: a question asked off the main window's thread is owned by a helper window of
    /// the asking thread, placed at the centre of the main window, and a modal box is
    /// never owned by another thread's window.
    #[cfg(windows)]
    #[test]
    fn a_question_off_the_window_thread_is_owned_by_a_window_of_its_own_thread() {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, GetWindowThreadProcessId,
        };
        let place = RECT {
            left: 100,
            top: 200,
            right: 900,
            bottom: 800,
        };
        std::thread::spawn(move || {
            let window = helper_owner_over(&place);
            assert_ne!(window, 0, "Windows made the helper window");
            let owner = QuestionOwner {
                window,
                helper: true,
            };
            let handle = owner.window() as windows_sys::Win32::Foundation::HWND;
            // SAFETY: reads of a window this thread just made.
            unsafe {
                let mut process = 0u32;
                assert_eq!(
                    GetWindowThreadProcessId(handle, &mut process),
                    GetCurrentThreadId()
                );
                let mut at: RECT = std::mem::zeroed();
                assert_ne!(GetWindowRect(handle, &mut at), 0);
                assert_eq!((at.left, at.top), (500, 500));
            }
            drop(owner);
            // SAFETY: a handle read after destruction answers "no window".
            assert_eq!(
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(handle) },
                0
            );
        })
        .join()
        .unwrap();
        // The box and the credentials window take their owner from `question_owner`.
        let source = include_str!("native_question.rs");
        let show = &source[source.find("fn show(").unwrap()..];
        let show = &show[..show.find("\n}\n").unwrap()];
        assert!(show.contains("let owner = question_owner();"));
        assert!(!show.contains("owner_window()"));
    }

    #[test]
    fn every_windows_question_in_this_crate_goes_through_the_one_helper() {
        // A new MessageBoxW call elsewhere would skip the owner and the test guard.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        let mut offenders = Vec::new();
        while let Some(folder) = stack.pop() {
            for entry in std::fs::read_dir(&folder).expect("source folder") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs")
                    || path.file_name().and_then(|n| n.to_str()) == Some("native_question.rs")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("source text");
                for needle in ["MessageBoxW", "MessageBoxA", "CredUIPrompt", "TaskDialog"] {
                    if text.contains(needle) {
                        offenders.push(format!("{} ({needle})", path.display()));
                    }
                }
            }
        }
        assert!(offenders.is_empty(), "{offenders:?}");
    }
}
